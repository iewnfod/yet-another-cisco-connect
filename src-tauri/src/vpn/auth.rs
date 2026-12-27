//! Bridge between OpenConnect's synchronous authentication callback and the
//! interface.
//!
//! `authentication_handler` runs on the VPN thread and must return the filled
//! form. Fields the application can fill by itself (configured user name,
//! secrets read from 1Password) are submitted without asking. The rest is
//! sent to the interface as an event, and the callback waits on a condition
//! variable until the interface submits or cancels.

use std::{
    collections::HashMap,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime};

use crate::onepassword::OpCli;

use super::{Message, lock};

/// Event carrying a form that needs user input.
pub const EVENT_AUTH_FORM: &str = "yacc:auth-form";
/// Event telling the interface that the form was submitted or cancelled.
pub const EVENT_AUTH_DONE: &str = "yacc:auth-done";

/// How a field is presented. The interface picks a widget by this value.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum FieldKind {
    Text,
    Password,
    /// A one-time password: a password widget, usually shorter.
    Otp,
    Select,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthChoice {
    pub name: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthField {
    /// Form option name; the key of the submitted value.
    pub name: String,
    pub kind: FieldKind,
    /// Label supplied by the gateway, when it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Choices of a `select` field.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub choices: Vec<AuthChoice>,
    /// Value the gateway preselected or suggested.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub value: Option<String>,
}

/// The form as the interface renders it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthFormView {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub fields: Vec<AuthField>,
}

/// Values submitted by the interface for one form.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthFormReply {
    pub form_id: u64,
    pub values: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("the form is no longer waiting for input")]
    NotPending,
}

/// Commands report failures to the frontend as the rendered message.
impl Serialize for AuthError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

enum Reply {
    Values(HashMap<String, String>),
    Cancelled,
}

struct Pending {
    id: u64,
    reply: Option<Reply>,
}

/// Shared between the VPN thread and the Tauri commands.
pub struct AuthBridge<R: Runtime> {
    app: AppHandle<R>,
    /// The form on screen, while it waits.
    pending: Mutex<Option<Pending>>,
    /// Notified when `pending` gains a reply.
    ready: Condvar,
    next_id: AtomicU64,
    /// Set by the interface before a form arrives; later forms are cancelled.
    cancel_requested: AtomicBool,
}

impl<R: Runtime> AuthBridge<R> {
    pub fn new(app: AppHandle<R>) -> Self {
        Self {
            app,
            pending: Mutex::new(None),
            ready: Condvar::new(),
            next_id: AtomicU64::new(0),
            cancel_requested: AtomicBool::new(false),
        }
    }

    /// Called by the interface with the filled fields.
    pub fn submit(&self, reply: AuthFormReply) -> Result<(), AuthError> {
        {
            let mut pending = lock(&self.pending);
            match pending.as_mut() {
                Some(slot) if slot.id == reply.form_id => {
                    slot.reply = Some(Reply::Values(reply.values));
                }
                _ => return Err(AuthError::NotPending),
            }
        }
        self.ready.notify_all();
        Ok(())
    }

    /// Called by the interface to cancel. A form on screen is answered right
    /// away; a form that arrives later is cancelled as well, until `reset`.
    pub fn cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
        {
            let mut pending = lock(&self.pending);
            if let Some(slot) = pending.as_mut() {
                slot.reply.get_or_insert(Reply::Cancelled);
            }
        }
        self.ready.notify_all();
    }

    /// Clears a cancellation, when a new connection starts.
    pub fn reset(&self) {
        self.cancel_requested.store(false, Ordering::SeqCst);
    }

    /// Whether the interface asked to cancel the current attempt.
    pub fn cancelled(&self) -> bool {
        self.cancel_requested.load(Ordering::SeqCst)
    }

    /// Hands a form to the interface and waits for the answer.
    fn ask(&self, view: AuthFormView) -> Reply {
        // A cancel requested before the form arrived applies to it as well.
        if self.cancelled() {
            return Reply::Cancelled;
        }
        *lock(&self.pending) = Some(Pending {
            id: view.id,
            reply: None,
        });
        let _ = self.app.emit(EVENT_AUTH_FORM, &view);

        let reply = {
            let mut pending = lock(&self.pending);
            loop {
                let answered = pending.as_mut().and_then(|slot| {
                    if slot.id == view.id {
                        slot.reply.take()
                    } else {
                        None
                    }
                });
                if let Some(reply) = answered {
                    break reply;
                }
                pending = self
                    .ready
                    .wait(pending)
                    .unwrap_or_else(|error| error.into_inner());
            }
        };
        // The form is over; a late submit must not reach the next one.
        *lock(&self.pending) = None;
        let _ = self.app.emit(EVENT_AUTH_DONE, ());
        reply
    }
}

/// Everything the handler needs for one connection attempt.
pub struct AuthContext<R: Runtime> {
    bridge: Arc<AuthBridge<R>>,
    username: Option<String>,
    password_ref: Option<String>,
    otp_ref: Option<String>,
    auth_group: Option<String>,
    op: Option<OpCli>,
    log: Box<dyn Fn(Message) + Send + Sync>,
}

impl<R: Runtime> AuthContext<R> {
    /// Prepares one connection attempt. `log` receives status messages.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        bridge: Arc<AuthBridge<R>>,
        username: Option<String>,
        password_ref: Option<String>,
        otp_ref: Option<String>,
        auth_group: Option<String>,
        op: Option<OpCli>,
        log: impl Fn(Message) + Send + Sync + 'static,
    ) -> Self {
        Self {
            bridge,
            username,
            password_ref,
            otp_ref,
            auth_group,
            op,
            log: Box::new(log),
        }
    }

    fn log(&self, message: Message) {
        (self.log)(message);
    }

    /// Fills what it can, asks the interface about the rest.
    pub fn handle(&self, form: &mut anyconnect::AuthForm<'_>) -> anyconnect::AuthFormResult {
        use anyconnect::{AuthFormResult, FormOptionKind};

        if self.bridge.cancelled() {
            return AuthFormResult::Cancelled;
        }
        // The gateway's own words belong in the log, newest last.
        for text in [form.banner(), form.message(), form.error()]
            .into_iter()
            .flatten()
        {
            self.log(Message::text(text));
        }

        // A configured group wins. Changing it makes the gateway send a new form.
        if let Some(group) = self.auth_group.clone()
            && !form.auth_group_choices().is_empty()
        {
            let selected = form.selected_auth_group().map(|choice| choice.name);
            if selected.as_deref() != Some(group.as_str()) && form.set_auth_group(&group).is_ok() {
                return AuthFormResult::NewGroup;
            }
        }

        let challenge = form.is_challenge();
        let mut fields = Vec::new();
        for mut option in form.options() {
            if option.is_ignored() {
                continue;
            }
            let kind = option.kind();
            let name = option.name().unwrap_or_default();
            if kind == FormOptionKind::Hidden {
                continue;
            }
            if option.is_auth_group() {
                if self.auth_group.is_none() {
                    fields.push(select_field(&mut option));
                }
                continue;
            }

            let second_auth = option.is_second_auth();
            let username = is_username(kind, second_auth, &name);
            // A challenge form asks for the second factor only. Its fields are
            // not flagged as such by the gateway, hence the form-wide check.
            let otp = is_otp(kind, second_auth) || (challenge && !username);
            let fill = if username {
                self.username.clone()
            } else if otp {
                self.otp_ref
                    .as_deref()
                    .and_then(|reference| self.read_secret(reference, true))
            } else if is_password(kind, second_auth) {
                self.password_ref
                    .as_deref()
                    .and_then(|reference| self.read_secret(reference, false))
            } else {
                None
            };
            match fill {
                Some(value) => {
                    let _ = option.set_value(value);
                }
                None => fields.push(input_field(&mut option, kind, otp, name)),
            }
        }

        if fields.is_empty() {
            return AuthFormResult::Submit;
        }
        let id = self
            .bridge
            .next_id
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let view = AuthFormView {
            id,
            banner: form.banner(),
            message: form.message(),
            error: form.error(),
            fields,
        };
        match self.bridge.ask(view) {
            Reply::Values(values) => {
                for mut option in form.options() {
                    if option.is_ignored() {
                        continue;
                    }
                    let name = option.name().unwrap_or_default();
                    if let Some(value) = values.get(&name) {
                        let _ = option.set_value(value);
                    }
                }
                AuthFormResult::Submit
            }
            Reply::Cancelled => AuthFormResult::Cancelled,
        }
    }

    /// Reads a secret through `op`, logging progress and failures. `None`
    /// when the value could not be read; the field then asks the user.
    fn read_secret(&self, reference: &str, otp: bool) -> Option<String> {
        self.log(Message::new(if otp {
            super::key::LOG_READING_OTP
        } else {
            super::key::LOG_READING_PASSWORD
        }));
        let read = match &self.op {
            Some(cli) => cli.read(reference, otp),
            None => Err(crate::onepassword::OpError::NotInstalled),
        };
        match read {
            Ok(value) => Some(value),
            Err(error) => {
                self.log(Message::with_arg(
                    super::key::LOG_OP_FAILED,
                    "detail",
                    error,
                ));
                None
            }
        }
    }
}

/// The user name of the primary login.
fn is_username(kind: anyconnect::FormOptionKind, second_auth: bool, name: &str) -> bool {
    kind == anyconnect::FormOptionKind::Text
        && !second_auth
        && name.eq_ignore_ascii_case("username")
}

/// The primary credential. Any password field outside the second factor
/// qualifies, including challenge forms that name it differently.
fn is_password(kind: anyconnect::FormOptionKind, second_auth: bool) -> bool {
    kind == anyconnect::FormOptionKind::Password && !second_auth
}

/// A second-factor field: a token, or anything the gateway marked as such.
fn is_otp(kind: anyconnect::FormOptionKind, second_auth: bool) -> bool {
    kind == anyconnect::FormOptionKind::Token
        || (second_auth
            && matches!(
                kind,
                anyconnect::FormOptionKind::Password | anyconnect::FormOptionKind::Text
            ))
}

fn select_field(option: &mut anyconnect::FormOption<'_>) -> AuthField {
    AuthField {
        name: option.name().unwrap_or_default(),
        kind: FieldKind::Select,
        label: option.label(),
        choices: option
            .choices()
            .into_iter()
            .map(|choice| AuthChoice {
                name: choice.name,
                label: choice.label,
            })
            .collect(),
        value: option.value(),
    }
}

fn input_field(
    option: &mut anyconnect::FormOption<'_>,
    kind: anyconnect::FormOptionKind,
    otp: bool,
    name: String,
) -> AuthField {
    let kind = if otp {
        FieldKind::Otp
    } else if kind == anyconnect::FormOptionKind::Password {
        FieldKind::Password
    } else {
        FieldKind::Text
    };
    // A password is never prefilled; a text field may carry a suggestion.
    let value = (kind == FieldKind::Text)
        .then(|| option.value())
        .flatten()
        .filter(|value| !value.is_empty());
    AuthField {
        name,
        kind,
        label: option.label(),
        choices: Vec::new(),
        value,
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, thread, time::Duration};

    use tauri::test::{mock_builder, mock_context, noop_assets};

    use super::*;

    /// Bridges over Tauri's mock runtime: events go nowhere, the sync logic is real.
    fn bridge() -> Arc<AuthBridge<tauri::test::MockRuntime>> {
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        Arc::new(AuthBridge::new(app.handle().clone()))
    }

    fn view(id: u64) -> AuthFormView {
        AuthFormView {
            id,
            banner: None,
            message: None,
            error: None,
            fields: Vec::new(),
        }
    }

    fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// Runs `ask` on another thread; the test answers from here. The result
    /// must arrive within a few seconds, otherwise the test fails instead of
    /// hanging.
    fn ask_in_background(
        bridge: Arc<AuthBridge<tauri::test::MockRuntime>>,
        id: u64,
    ) -> std::sync::mpsc::Receiver<Reply> {
        let (sender, receiver) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let _ = sender.send(bridge.ask(view(id)));
        });
        receiver
    }

    fn answer(waiter: std::sync::mpsc::Receiver<Reply>) -> Reply {
        waiter
            .recv_timeout(Duration::from_secs(5))
            .expect("the bridge did not return the answer")
    }

    #[test]
    fn a_submitted_form_answers_the_waiting_callback() {
        let bridge = bridge();
        let waiter = ask_in_background(Arc::clone(&bridge), 1);
        thread::sleep(Duration::from_millis(20));

        let reply = AuthFormReply {
            form_id: 1,
            values: values(&[("username", "alice"), ("password", "secret")]),
        };
        bridge.submit(reply).unwrap();
        match answer(waiter) {
            Reply::Values(values) => {
                assert_eq!(values.get("password").map(String::as_str), Some("secret"))
            }
            Reply::Cancelled => panic!("the form was submitted, not cancelled"),
        }
    }

    #[test]
    fn only_the_form_on_screen_accepts_a_submit() {
        let bridge = bridge();
        let stray = AuthFormReply {
            form_id: 7,
            values: HashMap::new(),
        };
        assert_eq!(bridge.submit(stray), Err(AuthError::NotPending));

        let waiter = ask_in_background(Arc::clone(&bridge), 1);
        thread::sleep(Duration::from_millis(20));
        let wrong = AuthFormReply {
            form_id: 2,
            values: HashMap::new(),
        };
        assert_eq!(
            bridge.submit(wrong),
            Err(AuthError::NotPending),
            "ids must match"
        );

        let right = AuthFormReply {
            form_id: 1,
            values: HashMap::new(),
        };
        bridge.submit(right).unwrap();
        assert!(matches!(answer(waiter), Reply::Values(_)));
    }

    #[test]
    fn a_late_submit_does_not_reach_the_next_form() {
        let bridge = bridge();
        let first = ask_in_background(Arc::clone(&bridge), 1);
        thread::sleep(Duration::from_millis(20));
        bridge
            .submit(AuthFormReply {
                form_id: 1,
                values: values(&[("answer", "111111")]),
            })
            .unwrap();
        answer(first);

        let second = ask_in_background(Arc::clone(&bridge), 2);
        thread::sleep(Duration::from_millis(20));
        let stale = AuthFormReply {
            form_id: 1,
            values: values(&[("answer", "000000")]),
        };
        assert_eq!(bridge.submit(stale), Err(AuthError::NotPending));
        bridge
            .submit(AuthFormReply {
                form_id: 2,
                values: values(&[("answer", "222222")]),
            })
            .unwrap();
        match answer(second) {
            Reply::Values(values) => {
                assert_eq!(values.get("answer").map(String::as_str), Some("222222"))
            }
            Reply::Cancelled => panic!("the second form was submitted"),
        }
    }

    #[test]
    fn cancel_ends_the_form_on_screen() {
        let bridge = bridge();
        let waiter = ask_in_background(Arc::clone(&bridge), 1);
        thread::sleep(Duration::from_millis(20));
        bridge.cancel();
        assert!(matches!(answer(waiter), Reply::Cancelled));
    }

    #[test]
    fn a_cancel_outlives_the_form_and_is_cleared_by_reset() {
        let bridge = bridge();
        // Cancel before any form exists: the next form must not wait.
        bridge.cancel();
        assert!(matches!(bridge.ask(view(1)), Reply::Cancelled));

        bridge.reset();
        let waiter = ask_in_background(Arc::clone(&bridge), 2);
        thread::sleep(Duration::from_millis(20));
        bridge
            .submit(AuthFormReply {
                form_id: 2,
                values: HashMap::new(),
            })
            .unwrap();
        assert!(matches!(answer(waiter), Reply::Values(_)));
    }

    #[test]
    fn field_roles_follow_kind_and_flags() {
        use anyconnect::FormOptionKind as Kind;
        assert!(is_username(Kind::Text, false, "username"));
        assert!(is_username(Kind::Text, false, "UserName"));
        assert!(
            !is_username(Kind::Text, true, "username"),
            "a secondary user name is typed by the user"
        );
        assert!(!is_username(Kind::Password, false, "username"));

        assert!(is_password(Kind::Password, false));
        assert!(
            !is_password(Kind::Password, true),
            "the second factor is not the account password"
        );
        assert!(!is_password(Kind::Text, false));

        assert!(is_otp(Kind::Token, false));
        assert!(is_otp(Kind::Password, true));
        assert!(is_otp(Kind::Text, true));
        assert!(!is_otp(Kind::Password, false));
    }

    #[test]
    fn replies_carry_the_frontend_field_names() {
        let reply: AuthFormReply =
            serde_json::from_str(r#"{"formId":4,"values":{"answer":"123456"}}"#).unwrap();
        assert_eq!(reply.form_id, 4);
        assert_eq!(
            reply.values.get("answer").map(String::as_str),
            Some("123456")
        );
    }

    #[test]
    fn views_leave_absent_text_out_of_the_payload() {
        let payload = serde_json::to_value(view(3)).unwrap();
        assert_eq!(payload, serde_json::json!({ "id": 3, "fields": [] }));
    }
}
