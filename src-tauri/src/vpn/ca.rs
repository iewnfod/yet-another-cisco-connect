//! Locates the system CA bundle for OpenConnect.
//!
//! The release build enables the `bundled-openssl` feature, so `anyconnect-sys`
//! links a copy of OpenSSL compiled from source. That copy has `OPENSSLDIR`
//! baked in as the build machine's install prefix (`/usr/local/ssl`), which
//! does not exist on the user's machine. OpenSSL's default trust-store lookup
//! (`SSL_CTX_set_default_verify_paths`, which OpenConnect calls and whose
//! result it ignores) therefore finds nothing, and every gateway is refused
//! with "unable to get local issuer certificate".
//!
//! Handing OpenConnect an explicit CA file fixes that in both build modes.
//! It is what `openconnect --cafile` does, and the file is added to the trust
//! store on top of whatever the default lookup already loaded, so a
//! dynamically linked build merely loads the same bundle twice.

use std::path::Path;

/// CA bundle locations, probed in order. Covers Debian/Ubuntu, Arch, Alpine,
/// Fedora/RHEL and openSUSE.
pub const CANDIDATES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/ssl/cert.pem",
    "/etc/pki/tls/cacert.pem",
];

/// The first bundle from [`CANDIDATES`] that exists on this machine.
///
/// `None` means the trust store lives elsewhere; OpenConnect then falls back
/// to OpenSSL's own lookup, exactly as before.
pub fn system_ca_file() -> Option<&'static str> {
    first_existing(CANDIDATES)
}

fn first_existing<'a>(candidates: &[&'a str]) -> Option<&'a str> {
    candidates
        .iter()
        .copied()
        .find(|path| Path::new(path).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_existing_returns_the_first_present_path_in_order() {
        let dir = std::env::temp_dir().join(format!("yacc-ca-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bundle = dir.join("bundle.crt");
        std::fs::write(&bundle, b"").unwrap();
        let bundle = bundle.to_str().unwrap();
        let missing = dir.join("missing.crt");
        let missing = missing.to_str().unwrap();

        assert_eq!(
            first_existing(&[missing, bundle, CANDIDATES[0]]),
            Some(bundle)
        );
        assert_eq!(first_existing(&[missing, missing]), None);
        assert_eq!(first_existing(&[]), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn system_ca_file_only_returns_a_candidate_that_exists() {
        if let Some(path) = system_ca_file() {
            assert!(CANDIDATES.contains(&path));
            assert!(Path::new(path).is_file());
        }
    }

    // Network check against a real gateway. Run by hand:
    //   cargo test --features bundled-openssl -- --ignored --nocapture ca_
    //
    // It clears SSL_CERT_FILE and SSL_CERT_DIR first. cargo sets both in its
    // own process (for libgit2) and every `cargo run` / `cargo test` child
    // inherits them, which would hand the bundled OpenSSL a trust store and
    // hide exactly the state an installed app starts in.
    //
    // A pinned profile is deliberately not covered here: OpenConnect loads the
    // CA file regardless of its system-trust setting, so with one present a
    // wrong pin is never checked. That is why `drive` skips the CA file for
    // such profiles.
    #[test]
    #[ignore]
    fn ca_file_makes_the_gateway_certificate_verify_under_bundled_openssl() {
        use anyconnect::AuthFormResult;

        // SAFETY: no other test in this binary reads these variables.
        unsafe {
            std::env::remove_var("SSL_CERT_FILE");
            std::env::remove_var("SSL_CERT_DIR");
        }
        let gateway = std::env::var("YACC_PROBE_GATEWAY")
            .unwrap_or_else(|_| "https://vpn2fa.hku.hk".to_string());
        // `true` once the gateway shows its login form, i.e. the TLS handshake
        // and certificate check both passed.
        let reaches_login_form = |ca_file: Option<&str>| {
            let form_shown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let mut client = anyconnect::Client::builder()
                .url(gateway.as_str())
                .user_agent("yacc-ca-probe")
                .authentication_handler({
                    let form_shown = std::sync::Arc::clone(&form_shown);
                    move |_| {
                        form_shown.store(true, std::sync::atomic::Ordering::SeqCst);
                        AuthFormResult::Cancelled
                    }
                })
                .certificate_validator(|_| false)
                .build()
                .unwrap();
            if let Some(path) = ca_file {
                client.set_ca_file(path).unwrap();
            }
            let _ = client.obtain_cookie();
            form_shown.load(std::sync::atomic::Ordering::SeqCst)
        };

        let on_its_own = reaches_login_form(None);
        let with_bundle = reaches_login_form(system_ca_file());
        println!(
            "reaches login form — on its own: {on_its_own}, with system bundle: {with_bundle}"
        );

        if cfg!(feature = "bundled-openssl") {
            assert!(!on_its_own, "bundled OpenSSL found a trust store by itself");
        }
        assert!(with_bundle, "gateway not reached with the system CA bundle");
    }
}
