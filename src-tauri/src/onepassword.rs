//! Access to 1Password through the officially installed `op` CLI.
//!
//! There is no Rust SDK. Secrets are read by running `op read` in a child
//! process. When the desktop app's integration session has expired, the user
//! confirms a PolKit prompt before `op` returns, so one call may take long.
//!
//! The desktop app grants that authorization only to a process with a
//! controlling terminal: it is bound to a "terminal session". An app started
//! from a launcher has none, and `op` is then refused (`InvalidClientInfo` in
//! the app's log). When this process has no controlling terminal, `op` is
//! given a pseudo-terminal as its controlling terminal instead. The pty is
//! not used for I/O; the standard streams stay redirected, so no secret
//! passes through it.

use std::{
    ffi::{CStr, CString, OsStr},
    fs, io,
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::{fs::PermissionsExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

/// Executable name of the 1Password CLI.
pub const CLI: &str = "op";
/// Upper bound for a read. Covers the time the user needs to confirm a prompt.
const READ_TIMEOUT: Duration = Duration::from_secs(300);
/// Upper bound for commands that never wait for the user.
const QUICK_TIMEOUT: Duration = Duration::from_secs(15);
const OTP_ATTRIBUTE: &str = "attribute=otp";
const POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("`op` is not installed or not on PATH")]
    NotInstalled,
    #[error("`op` exited with status {0}: {1}")]
    Failed(i32, String),
    #[error("`op` did not finish within the time limit")]
    TimedOut,
    #[error("`op` could not be started: {0}")]
    Spawn(#[from] io::Error),
    #[error("invalid secret reference `{0}`")]
    InvalidReference(String),
}

/// Errors cross the command boundary as their rendered message.
impl serde::Serialize for OpError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// A secret reference names at least a vault and an item: `op://vault/item[/field]`.
/// The scheme makes a leading dash impossible, so the value can never be
/// parsed as another `op` option.
pub fn is_secret_reference(value: &str) -> bool {
    value.strip_prefix("op://").is_some_and(|rest| {
        let mut parts = rest.split('/');
        parts.next().is_some_and(|part| !part.is_empty())
            && parts.next().is_some_and(|part| !part.is_empty())
    })
}

/// Builds the reference handed to `op read`.
fn read_reference(reference: &str, otp: bool) -> Result<String, OpError> {
    if !is_secret_reference(reference) {
        return Err(OpError::InvalidReference(reference.to_owned()));
    }
    if otp && !reference.contains("attribute=") {
        Ok(format!("{reference}?{OTP_ATTRIBUTE}"))
    } else {
        Ok(reference.to_owned())
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Whether this process has a controlling terminal.
///
/// A process neither gains nor loses its controlling terminal while it runs,
/// so this is decided once.
fn has_controlling_terminal() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| {
        // SAFETY: opens the device that always names this process's
        // controlling terminal, if any; the descriptor is closed again.
        unsafe {
            let fd = libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
            if fd == -1 {
                return false;
            }
            libc::close(fd);
            true
        }
    })
}

/// Master end of a pseudo-terminal, whose slave is made the child's
/// controlling terminal. The master stays open until `run` returns; see the
/// module notes for why `op` needs this.
struct ControllingPty {
    /// Never read or written: holding it open is what keeps the terminal
    /// alive for the child. Closing it would hang up the child's terminal.
    #[allow(dead_code)]
    master: OwnedFd,
    slave_path: CString,
}

impl ControllingPty {
    /// Opens a fresh pseudo-terminal pair. `None` when the system has no
    /// pseudo-terminal available; the caller then runs `op` as before.
    fn open() -> Option<Self> {
        // SAFETY: every call operates on the master opened two lines above
        // or on a path obtained from it; each failure closes the master.
        unsafe {
            let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
            if master == -1 {
                return None;
            }
            if libc::grantpt(master) == -1 || libc::unlockpt(master) == -1 {
                libc::close(master);
                return None;
            }
            let mut buffer = [0 as libc::c_char; 256];
            if libc::ptsname_r(master, buffer.as_mut_ptr(), buffer.len()) != 0 {
                libc::close(master);
                return None;
            }
            let slave_path = CStr::from_ptr(buffer.as_ptr()).to_owned();
            Some(Self {
                // SAFETY: `master` is a fresh, owned descriptor.
                master: OwnedFd::from_raw_fd(master),
                slave_path,
            })
        }
    }

    /// Makes the slave the controlling terminal of the calling process.
    ///
    /// Runs in the forked child between `fork` and `exec`, so it only uses
    /// async-signal-safe calls.
    fn attach(&self) -> io::Result<()> {
        // SAFETY: the caller is a freshly forked child and not a process-group
        // leader, so `setsid` succeeds; the other calls use a path owned by
        // `self` and a descriptor opened and closed within this function.
        unsafe {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            let slave = libc::open(self.slave_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
            if slave == -1 {
                return Err(io::Error::last_os_error());
            }
            let attached = libc::ioctl(slave, libc::TIOCSCTTY, 0) != -1;
            let error = (!attached).then(io::Error::last_os_error);
            libc::close(slave);
            match error {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }
    }
}

/// The `op` executable located on `PATH`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpCli {
    path: PathBuf,
}

/// A finished child process, as far as callers need it.
#[derive(Debug)]
struct Output {
    stdout: Vec<u8>,
}

impl OpCli {
    /// Locates the CLI in the directories of the given `PATH` value.
    pub fn find_in_path(path_variable: &OsStr) -> Option<Self> {
        path_variable
            .to_string_lossy()
            .split(':')
            .filter(|directory| !directory.is_empty())
            .map(|directory| Path::new(directory).join(CLI))
            .find(|candidate| is_executable_file(candidate))
            .map(|path| Self { path })
    }

    /// Locates the CLI on the process `PATH`.
    pub fn detect() -> Option<Self> {
        Self::find_in_path(&std::env::var_os("PATH").unwrap_or_default())
    }

    /// Output of `op --version`, with surrounding whitespace removed.
    pub fn version(&self) -> Result<String, OpError> {
        let output = self.run(&["--version"], QUICK_TIMEOUT)?;
        decode(output.stdout)
    }

    /// Reads one secret reference. `otp` selects the one-time-password
    /// attribute of the referenced field.
    pub fn read(&self, reference: &str, otp: bool) -> Result<String, OpError> {
        let reference = read_reference(reference, otp)?;
        let output = self.run(&["read", &reference], READ_TIMEOUT)?;
        let value = decode(output.stdout)?;
        Ok(value.trim_end_matches(['\r', '\n']).to_owned())
    }

    /// Runs `op` with the given arguments and waits up to `timeout`.
    fn run(&self, args: &[&str], timeout: Duration) -> Result<Output, OpError> {
        // stdin is closed so that `op` never waits for terminal input.
        let mut command = Command::new(&self.path);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // See the module notes: without a controlling terminal the desktop app
        // refuses to authorize `op`. The master is held until this function
        // returns so the terminal outlives the child.
        let pty = (!has_controlling_terminal())
            .then(ControllingPty::open)
            .flatten()
            .map(Arc::new);
        if let Some(child_pty) = pty.clone() {
            // SAFETY: `attach` only calls async-signal-safe functions.
            unsafe {
                command.pre_exec(move || child_pty.attach());
            }
        }
        let mut child = command.spawn()?;
        let deadline = Instant::now() + timeout;
        loop {
            match child.try_wait()? {
                Some(status) => {
                    let output = child.wait_with_output()?;
                    if status.success() {
                        return Ok(Output {
                            stdout: output.stdout,
                        });
                    }
                    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                    // `code` is None when the process was killed by a signal.
                    return Err(OpError::Failed(status.code().unwrap_or(-1), stderr));
                }
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(OpError::TimedOut);
                }
                None => std::thread::sleep(POLL_INTERVAL),
            }
        }
    }
}

fn decode(bytes: Vec<u8>) -> Result<String, OpError> {
    let text = String::from_utf8(bytes)
        .map_err(|_| OpError::Failed(0, "output is not UTF-8".to_owned()))?;
    Ok(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::tempdir::TempDir;
    use super::*;

    const PASSWORD: &str = "op://Work/VPN/password";

    #[test]
    fn otp_references_gain_the_otp_attribute_once() {
        assert_eq!(read_reference(PASSWORD, false).unwrap(), PASSWORD);
        assert_eq!(
            read_reference("op://Work/VPN/one-time password", true).unwrap(),
            "op://Work/VPN/one-time password?attribute=otp"
        );
        assert_eq!(
            read_reference("op://Work/VPN/code?attribute=otp", true).unwrap(),
            "op://Work/VPN/code?attribute=otp"
        );
    }

    #[test]
    fn references_outside_the_op_scheme_are_rejected() {
        for reference in [
            "1password://Work/VPN/password",
            "op://Work",
            "op://Work/",
            "op://",
            "",
            "--account work",
        ] {
            assert!(
                !is_secret_reference(reference),
                "expected `{reference}` to be rejected"
            );
            assert!(matches!(
                read_reference(reference, false),
                Err(OpError::InvalidReference(_))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn cli_is_looked_up_in_path_directories_only() {
        let (directory, cli) = fake_cli("exit 0");
        let parent = directory.path().to_string_lossy().into_owned();
        let found = OpCli::find_in_path(OsStr::new(&format!("/nonexistent:{parent}")));
        assert_eq!(found, Some(cli));
        assert!(OpCli::find_in_path(OsStr::new("/nonexistent")).is_none());
        assert!(OpCli::find_in_path(OsStr::new("")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn read_passes_the_reference_and_trims_the_trailing_newline() {
        let (_directory, cli) = fake_cli(r#"printf '%s\n' "$1 $2"; printf 'noise' >&2"#);
        assert_eq!(
            cli.read(PASSWORD, false).unwrap(),
            "read op://Work/VPN/password"
        );
        assert_eq!(
            cli.read("op://Work/VPN/code", true).unwrap(),
            "read op://Work/VPN/code?attribute=otp"
        );
        assert_eq!(cli.version().unwrap(), "--version");
    }

    #[cfg(unix)]
    #[test]
    fn invalid_references_never_start_a_process() {
        let (_directory, cli) = fake_cli("exit 0");
        assert!(matches!(
            cli.read("--account work", false),
            Err(OpError::InvalidReference(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn failures_report_status_and_stderr() {
        let (_directory, cli) = fake_cli(r#"echo 'not signed in' >&2; exit 1"#);
        match cli.read(PASSWORD, false) {
            Err(OpError::Failed(code, stderr)) => {
                assert_eq!(code, 1);
                assert_eq!(stderr, "not signed in");
            }
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn hanging_processes_are_killed_at_the_deadline() {
        let (_directory, cli) = fake_cli("sleep 30");
        let started = Instant::now();
        let result = cli.run(&["read", PASSWORD], Duration::from_millis(300));
        assert!(matches!(result, Err(OpError::TimedOut)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn op_gets_a_controlling_terminal() {
        // Under `cargo test` this process has no controlling terminal, so the
        // child gets one from a pty; started from a terminal it inherits it.
        let (_directory, cli) =
            fake_cli("if (exec 3<>/dev/tty) 2>/dev/null; then echo tty; else echo notty; fi");
        let output = cli.run(&[], QUICK_TIMEOUT).unwrap();
        assert_eq!(decode(output.stdout).unwrap(), "tty");
    }

    /// Creates an executable shell script named `op` in a temporary directory.
    #[cfg(unix)]
    fn fake_cli(body: &str) -> (TempDir, OpCli) {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join(CLI);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        (directory, OpCli { path })
    }
}

/// Owner of a temporary directory, so the tests need no extra crate.
#[cfg(test)]
pub(crate) mod tempdir {
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicUsize, Ordering},
    };

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    pub(crate) struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        pub(crate) fn new() -> std::io::Result<Self> {
            let unique = format!(
                "yacc-test-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(unique);
            fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
