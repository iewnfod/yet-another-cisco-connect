//! Connection management: one thread per connection attempt, plus the state
//! and log events the interface subscribes to.
//!
//! ```text
//!   connect() ──▶ VPN thread ─ obtain_cookie ─ make_cstp_connection ─ setup_tun_fd
//!                 │                                          │
//!                 │                    socketpair ── Stack ── SOCKS5 listener
//!                 │                                          │
//!                 └──────────── run_mainloop ◀── CommandHandle::Cancel ── disconnect()
//! ```
//!
//! The interface never sees OpenConnect's own progress output (the safe crate
//! does not expose it), so this module is the only source of log lines.

pub mod auth;
mod ca;

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
use tauri_plugin_opener::OpenerExt;
use tokio::net::TcpListener;

use crate::config::{Profile, Settings};
use crate::onepassword::OpCli;
use crate::proxy::socks5;
use crate::stack::{Stack, StackNet, device};

pub use auth::{AuthBridge, AuthFormReply};

/// Event carrying the connection state.
pub const EVENT_STATE: &str = "yacc:state";
/// Event carrying one log line.
pub const EVENT_LOG: &str = "yacc:log";

/// Seconds without a response before the tunnel is considered dead.
const RECONNECT_TIMEOUT: i32 = 300;
/// Seconds between reconnection attempts.
const RECONNECT_INTERVAL: i32 = 30;
/// Seconds between DTLS connection attempts.
const DTLS_ATTEMPT_PERIOD: i32 = 60;

/// Start of the User-Agent, the same one OpenConnect's own command line sends.
/// Newer Cisco servers check this header (OpenConnect changed its default in
/// 9.20 for that reason); the Rust wrapper's default, `anyconnect-rs/x.y`, is
/// not what they expect. OpenConnect appends its version to this string.
const USER_AGENT: &str = "AnyConnect-compatible OpenConnect VPN Agent";

/// Translation keys of every message this module emits. The interface owns
/// the wording; the backend only names it.
pub mod key {
    pub const LOG_TEXT: &str = "log.text";
    pub const LOG_CONNECTING: &str = "log.connecting";
    pub const LOG_READING_PASSWORD: &str = "log.readingPassword";
    pub const LOG_READING_OTP: &str = "log.readingOtp";
    pub const LOG_OP_FAILED: &str = "log.opFailed";
    pub const LOG_OPENING_BROWSER: &str = "log.openingBrowser";
    pub const LOG_SESSION: &str = "log.session";
    pub const LOG_LISTENING: &str = "log.listening";
    pub const LOG_CONNECTED: &str = "log.connected";
    pub const LOG_RECONNECTING: &str = "log.reconnecting";
    pub const LOG_RECONNECTED: &str = "log.reconnected";
    pub const LOG_ENDED: &str = "log.ended";
    pub const LOG_CANCELLED: &str = "log.cancelled";
    pub const ERROR_OP_MISSING: &str = "error.opMissing";
    pub const ERROR_CERT_REJECTED: &str = "error.certRejected";
    pub const ERROR_BAD_NETWORK: &str = "error.badNetwork";
    pub const ERROR_PROXY_BIND: &str = "error.proxyBind";
    pub const ERROR_CONNECT_FAILED: &str = "error.connectFailed";
}

/// A message for the interface: a translation key and its arguments.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Message {
    pub key: &'static str,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<&'static str, String>,
}

impl Message {
    pub const fn new(key: &'static str) -> Self {
        Self {
            key,
            args: BTreeMap::new(),
        }
    }

    /// A message with a single named argument.
    pub fn with_arg(key: &'static str, name: &'static str, value: impl std::fmt::Display) -> Self {
        Self {
            key,
            args: BTreeMap::from([(name, value.to_string())]),
        }
    }

    /// Text from the gateway, shown as it is.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            key: key::LOG_TEXT,
            args: BTreeMap::from([("text", text.into())]),
        }
    }
}

/// Connection state as the interface sees it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    Disconnected,
    Connecting,
    Connected,
    Error,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StateEvent {
    pub phase: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<Message>,
}

#[derive(Debug, thiserror::Error)]
pub enum VpnError {
    #[error("another profile is already connecting or connected")]
    Busy,
    #[error("the profile does not exist")]
    NotFound,
    #[error("the configuration could not be read: {0}")]
    Config(String),
    #[error("the VPN thread could not be started: {0}")]
    Spawn(#[from] std::io::Error),
}

/// Commands report failures to the frontend as the rendered message.
impl Serialize for VpnError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// How a finished attempt ended.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// The user asked for it.
    Cancelled,
    /// The main loop returned. `None` for a session that ended cleanly.
    Ended(Option<Message>),
}

/// How the local proxy is exposed once the tunnel is up.
pub struct ProxyConfig {
    /// `host:port` to listen on.
    listen: String,
    /// Clients have to present these; `None` leaves the proxy open.
    credentials: Option<socks5::Credentials>,
}

impl ProxyConfig {
    /// Takes the listen address and the access credentials from the settings.
    pub fn from_settings(settings: &Settings) -> Self {
        let credentials = match (&settings.socks5_user, &settings.socks5_password) {
            (Some(username), Some(password)) => {
                Some(socks5::Credentials::new(username.clone(), password.clone()))
            }
            _ => None,
        };
        Self {
            listen: settings.socks5_listen(),
            credentials,
        }
    }
}

/// Resources of one attempt, reachable from the commands while the thread runs.
struct Session {
    /// Set by `disconnect()`; checked before the main loop starts.
    stopping: AtomicBool,
    /// Command pipe of the main loop, present once the tunnel is up.
    command: Mutex<Option<anyconnect::CommandHandle>>,
    stack: Mutex<Option<Arc<Stack>>>,
    /// Task accepting SOCKS5 clients.
    proxy: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
}

impl Session {
    fn new() -> Self {
        Self {
            stopping: AtomicBool::new(false),
            command: Mutex::new(None),
            stack: Mutex::new(None),
            proxy: Mutex::new(None),
        }
    }

    fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(command) = lock(&self.command).as_ref() {
            let _ = command.send(anyconnect::Command::Cancel);
        }
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Releases everything the attempt created. Open proxy relays fail on
    /// their own once the stack is closed.
    fn teardown(&self) {
        if let Some(proxy) = lock(&self.proxy).take() {
            proxy.abort();
        }
        if let Some(stack) = lock(&self.stack).take() {
            stack.close();
        }
    }
}

/// Owns the single connection. Shared with the commands through Tauri state.
///
/// Generic over the runtime so the bridge can be exercised on Tauri's mock
/// runtime in tests; commands use the default.
pub struct Vpn<R: Runtime = tauri::Wry> {
    app: AppHandle<R>,
    state: Mutex<Option<StateEvent>>,
    session: Mutex<Option<Arc<Session>>>,
    auth: Arc<AuthBridge<R>>,
}

impl<R: Runtime> Vpn<R> {
    pub fn new(app: AppHandle<R>) -> Self {
        Self {
            auth: Arc::new(AuthBridge::new(app.clone())),
            app,
            state: Mutex::new(None),
            session: Mutex::new(None),
        }
    }

    pub fn auth(&self) -> &Arc<AuthBridge<R>> {
        &self.auth
    }

    /// Starts connecting `profile` in the background. The SOCKS5 listener
    /// is exposed as `proxy` describes once the tunnel is up.
    pub fn connect(self: &Arc<Self>, profile: Profile, proxy: ProxyConfig) -> Result<(), VpnError> {
        let mut slot = lock(&self.session);
        if slot.is_some() {
            return Err(VpnError::Busy);
        }
        // A cancellation left over from the previous attempt must not apply.
        self.auth.reset();
        let session = Arc::new(Session::new());
        *slot = Some(Arc::clone(&session));
        drop(slot);

        let vpn = Arc::clone(self);
        thread::Builder::new()
            .name("yacc-vpn".to_owned())
            .spawn(move || vpn.run(profile, proxy, session))?;
        Ok(())
    }

    /// Ends the current attempt, whichever stage it is in.
    pub fn disconnect(&self) {
        // The authentication callback returns first, so the thread never
        // waits for a form while the tunnel is being taken down.
        self.auth.cancel();
        let session = lock(&self.session).clone();
        if let Some(session) = session {
            session.stop();
        }
    }

    /// Last reported state, for an interface that subscribed late.
    pub fn state(&self) -> Option<StateEvent> {
        lock(&self.state).clone()
    }

    fn run(self: Arc<Self>, profile: Profile, proxy: ProxyConfig, session: Arc<Session>) {
        self.log(Message::with_arg(
            key::LOG_CONNECTING,
            "gateway",
            &profile.gateway,
        ));
        self.set_state(Phase::Connecting, Some(profile.id.clone()), None);

        let outcome = self.drive(&profile, &session, &proxy);
        session.teardown();
        // A newer attempt may have claimed the slot meanwhile; its state wins.
        let current = {
            let mut slot = lock(&self.session);
            let current = slot
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &session));
            if current {
                *slot = None;
            }
            current
        };
        if !current {
            return;
        }
        match outcome {
            Ok(Outcome::Cancelled) => {
                self.log(Message::new(key::LOG_CANCELLED));
                self.set_state(Phase::Disconnected, None, None);
            }
            Ok(Outcome::Ended(None)) => {
                self.log(Message::new(key::LOG_ENDED));
                self.set_state(Phase::Disconnected, None, None);
            }
            Ok(Outcome::Ended(Some(message))) | Err(message) => {
                self.log(message.clone());
                self.set_state(Phase::Error, Some(profile.id), Some(message));
            }
        }
    }

    /// The connection sequence, executed on the VPN thread.
    fn drive(
        &self,
        profile: &Profile,
        session: &Session,
        proxy: &ProxyConfig,
    ) -> Result<Outcome, Message> {
        let failed = |error: anyconnect::Error| {
            Message::with_arg(key::ERROR_CONNECT_FAILED, "detail", error)
        };
        let op = OpCli::detect();
        let needs_op = profile.password_ref.is_some() || profile.otp_ref.is_some();
        if needs_op && op.is_none() {
            return Err(Message::new(key::ERROR_OP_MISSING));
        }

        let app = self.app.clone();
        let context = auth::AuthContext::new(
            Arc::clone(&self.auth),
            profile.username.clone(),
            profile.password_ref.clone(),
            profile.otp_ref.clone(),
            profile.auth_group.clone(),
            op,
            move |message| {
                let _ = app.emit(EVENT_LOG, message);
            },
        );
        // Filled when the gateway certificate fails validation.
        let rejected = Arc::new(Mutex::new(None::<String>));

        let mut builder = anyconnect::Client::builder()
            .url(gateway_url(&profile.gateway))
            .user_agent(USER_AGENT);
        if let Some(hash) = &profile.server_cert_hash {
            builder = builder.server_certificate_hash(hash);
        }
        let opener = self.app.clone();
        let browser_app = self.app.clone();
        let reconnecting = self.app.clone();
        let reconnected = self.app.clone();
        let mut client = builder
            .authentication_handler(move |form| context.handle(form))
            // Untrusted certificates are refused. The reason is reported after
            // the attempt fails; pinning is the supported way to accept one.
            .certificate_validator({
                let rejected = Arc::clone(&rejected);
                move |error| {
                    let fingerprint = error.fingerprint.as_deref().unwrap_or("no fingerprint");
                    *lock(&rejected) = Some(format!("{} [{fingerprint}]", error.reason));
                    false
                }
            })
            .external_browser_handler(move |url| {
                let _ = browser_app.emit(EVENT_LOG, Message::new(key::LOG_OPENING_BROWSER));
                opener.opener().open_url(url, None::<&str>).is_ok()
            })
            .reconnecting_handler(move || {
                let _ = reconnecting.emit(EVENT_LOG, Message::new(key::LOG_RECONNECTING));
            })
            .reconnected_handler(move || {
                let _ = reconnected.emit(EVENT_LOG, Message::new(key::LOG_RECONNECTED));
            })
            .build()
            .map_err(failed)?;
        client
            .set_auth_group(profile.auth_group.as_deref())
            .map_err(failed)?;
        client.set_external_auth_allowed(true);
        client.set_log_level(anyconnect::LogLevel::Info);
        // The OpenSSL bundled by the release build has no usable default
        // trust store; see `ca`. A profile that pins the gateway certificate
        // gets no CA file: OpenConnect loads the CA file regardless of its
        // system-trust setting, so handing it one would let any publicly
        // trusted certificate through without matching the pin.
        if profile.server_cert_hash.is_none()
            && let Some(ca_file) = ca::system_ca_file()
        {
            client.set_ca_file(ca_file).map_err(failed)?;
        }

        match client.obtain_cookie() {
            Ok(()) => {}
            // The interface cancelled while a form was open: the gateway
            // reports it as a failure, which is not one.
            Err(_) if self.auth.cancelled() => return Ok(Outcome::Cancelled),
            Err(error) => {
                return Err(match lock(&rejected).clone() {
                    Some(reason) => Message::with_arg(key::ERROR_CERT_REJECTED, "detail", reason),
                    None => failed(error),
                });
            }
        }

        self.log(Message::new(key::LOG_SESSION));
        client.make_cstp_connection().map_err(failed)?;
        let report = client.network_config().map_err(failed)?;
        let net = StackNet::new(
            report.address.as_deref().unwrap_or_default(),
            report.netmask.as_deref().unwrap_or_default(),
            report.gateway.as_deref(),
            report.mtu,
            &report.dns,
        )
        .map_err(|detail| Message::with_arg(key::ERROR_BAD_NETWORK, "detail", detail))?;

        let io_message =
            |key: &'static str, error: std::io::Error| Message::with_arg(key, "detail", error);
        let (tunnel_end, stack_end) =
            device::socketpair().map_err(|error| io_message(key::ERROR_CONNECT_FAILED, error))?;
        let stack = Stack::spawn(stack_end, net)
            .map(Arc::new)
            .map_err(|error| io_message(key::ERROR_CONNECT_FAILED, error))?;
        client.setup_tun_fd(tunnel_end).map_err(failed)?;
        client.setup_dtls(DTLS_ATTEMPT_PERIOD).map_err(failed)?;
        *lock(&session.stack) = Some(Arc::clone(&stack));

        let listener = tauri::async_runtime::block_on(TcpListener::bind(&proxy.listen))
            .map_err(|error| io_message(key::ERROR_PROXY_BIND, error))?;
        let credentials = proxy.credentials.clone();
        let proxy_task = tauri::async_runtime::spawn(async move {
            // The listener is dropped when the task is aborted, which stops
            // new clients; errors only mean the listener is gone.
            let _ = socks5::serve(listener, Arc::clone(&stack), credentials).await;
        });
        *lock(&session.proxy) = Some(proxy_task);
        *lock(&session.command) = Some(client.command_handle().map_err(failed)?);

        self.log(Message::with_arg(
            key::LOG_LISTENING,
            "address",
            &proxy.listen,
        ));
        self.log(Message::with_arg(
            key::LOG_CONNECTED,
            "gateway",
            &profile.gateway,
        ));
        self.set_state(Phase::Connected, Some(profile.id.clone()), None);

        // A disconnect that arrived before the command pipe existed ends here.
        if session.is_stopping() {
            return Ok(Outcome::Cancelled);
        }
        match client.run_mainloop(RECONNECT_TIMEOUT, RECONNECT_INTERVAL) {
            Ok(()) => Ok(Outcome::Ended(None)),
            // `-EINTR` is how OpenConnect reports a local cancel.
            Err(anyconnect::Error::Native { code, .. }) if code == -libc::EINTR => {
                Ok(Outcome::Cancelled)
            }
            Err(error) => Ok(Outcome::Ended(Some(failed(error)))),
        }
    }

    fn log(&self, message: Message) {
        let _ = self.app.emit(EVENT_LOG, message);
    }

    fn set_state(&self, phase: Phase, profile_id: Option<String>, message: Option<Message>) {
        let event = StateEvent {
            phase,
            profile_id,
            message,
        };
        *lock(&self.state) = Some(event.clone());
        let _ = self.app.emit(EVENT_STATE, event);
    }
}

/// OpenConnect parses a bare host into an HTTPS URL, but a scheme the user
/// typed is kept.
fn gateway_url(gateway: &str) -> String {
    if gateway.contains("://") {
        gateway.to_owned()
    } else {
        format!("https://{gateway}")
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
