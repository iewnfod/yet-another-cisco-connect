//! Application configuration persisted as TOML through `tauri-plugin-store`.
//!
//! The store is a key/value map. The whole configuration lives under a single
//! key so that the on-disk file is one readable TOML document.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_store::{Store, StoreExt};

/// Store file name, relative to the app data directory.
pub const STORE_FILE: &str = "config.toml";
/// The store holds one key whose value is the whole configuration.
const STORE_KEY: &str = "app";
/// Directory, relative to the app data directory, that holds imported images.
pub const IMAGES_DIR: &str = "images";
/// Languages offered by the interface.
pub const LANGUAGES: [&str; 2] = ["zh-CN", "en"];

const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "svg"];
const HEX_DIGITS: usize = 6;
const BASE64_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
const MAX_IMAGE_NAME: usize = 128;

type BoxedError = Box<dyn std::error::Error + Send + Sync>;

/// Errors raised while validating, loading or storing the configuration.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("invalid color `{0}`: expected #RRGGBB")]
    InvalidColor(String),
    #[error("profile title must not be empty")]
    EmptyTitle,
    #[error("profile gateway must not be empty")]
    EmptyGateway,
    #[error("invalid secret reference `{0}`: expected op://vault/item/field")]
    InvalidReference(String),
    #[error("invalid server certificate hash `{0}`")]
    InvalidCertHash(String),
    #[error("invalid image name `{0}`")]
    InvalidImageName(String),
    #[error("unsupported or missing image type `{0}`")]
    UnsupportedImage(String),
    #[error("invalid SOCKS5 listen address")]
    InvalidListenAddress,
    #[error("the SOCKS5 username and password must be set together, or neither")]
    IncompleteProxyAuth,
    #[error("the SOCKS5 username and password must not exceed 255 bytes")]
    ProxyCredentialTooLong,
    #[error("unsupported language `{0}`")]
    InvalidLanguage(String),
    #[error("the profile does not exist")]
    NotFound,
    #[error("the profile is connecting or connected")]
    ProfileInUse,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Store(#[from] tauri_plugin_store::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Tauri(#[from] tauri::Error),
}

/// Commands report failures to the frontend as the rendered message.
impl Serialize for ConfigError {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// Global settings. `language` is `None` until the user picks one.
///
/// Field names are camelCase on both sides of the command boundary and in
/// the TOML file. TOML has no null, so absent optional fields are left out.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub socks5_host: String,
    pub socks5_port: u16,
    /// Accent color used where no profile context exists.
    pub accent_color: String,
    /// Clients of the local proxy have to present this pair. Unset leaves the
    /// proxy open. The password is stored as it is: the proxy needs it on
    /// every start, and it protects access to the tunnel, not an account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub socks5_user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub socks5_password: Option<String>,
    /// Closing the window hides it and keeps the connection up; the
    /// application then ends from the tray menu. Off closes as before.
    pub close_to_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: None,
            socks5_host: "127.0.0.1".to_owned(),
            socks5_port: 1080,
            accent_color: "#1A73E8".to_owned(),
            socks5_user: None,
            socks5_password: None,
            close_to_tray: true,
        }
    }
}

/// One connection profile. Passwords are never stored: the profile keeps
/// optional 1Password secret references instead.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Gateway host, optionally with port and path.
    pub gateway: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_color: Option<String>,
    /// Card background color. Drives the automatic text color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    /// File name inside the images directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_image: Option<String>,
    /// File name inside the images directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// `op://vault/item/field` for the account password.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_ref: Option<String>,
    /// `op://vault/item/field` for the one-time password field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub otp_ref: Option<String>,
    /// Authentication group to preselect, when the gateway offers several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_group: Option<String>,
    /// OpenConnect `--servercert` value for gateways with a pinned certificate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_cert_hash: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct AppConfig {
    pub settings: Settings,
    pub profile: Vec<Profile>,
}

impl AppConfig {
    /// Trims input and rejects values the application cannot use.
    pub fn normalize(&mut self) -> Result<(), ConfigError> {
        self.settings.normalize()?;
        for profile in &mut self.profile {
            profile.normalize()?;
        }
        Ok(())
    }

    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profile.iter().find(|profile| profile.id == id)
    }

    /// Replaces the profile with the same id, or appends it.
    pub fn upsert(&mut self, profile: Profile) {
        match self
            .profile
            .iter_mut()
            .find(|existing| existing.id == profile.id)
        {
            Some(existing) => *existing = profile,
            None => self.profile.push(profile),
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.profile.len();
        self.profile.retain(|profile| profile.id != id);
        before != self.profile.len()
    }
}

impl Settings {
    /// `host:port` in socket notation; IPv6 literals are bracketed.
    pub fn socks5_listen(&self) -> String {
        let host = self.socks5_host.trim();
        let bracketed = host.starts_with('[') && host.ends_with(']');
        if host.contains(':') && !bracketed {
            format!("[{host}]:{}", self.socks5_port)
        } else {
            format!("{host}:{}", self.socks5_port)
        }
    }

    fn normalize(&mut self) -> Result<(), ConfigError> {
        self.socks5_host = self.socks5_host.trim().to_owned();
        if self.socks5_host.is_empty() || self.socks5_port == 0 {
            return Err(ConfigError::InvalidListenAddress);
        }
        self.accent_color = normalize_color(&self.accent_color)?;
        if let Some(language) = &self.language
            && !LANGUAGES.contains(&language.as_str())
        {
            return Err(ConfigError::InvalidLanguage(language.clone()));
        }
        self.socks5_user = clean_optional(&self.socks5_user);
        // A password may start or end with a space; only an empty one is unset.
        self.socks5_password = self
            .socks5_password
            .take_if(|password| !password.is_empty());
        if self.socks5_user.is_some() != self.socks5_password.is_some() {
            return Err(ConfigError::IncompleteProxyAuth);
        }
        if [&self.socks5_user, &self.socks5_password]
            .into_iter()
            .flatten()
            .any(|value| value.len() > u8::MAX as usize)
        {
            return Err(ConfigError::ProxyCredentialTooLong);
        }
        Ok(())
    }
}

impl Profile {
    fn normalize(&mut self) -> Result<(), ConfigError> {
        self.id = self.id.trim().to_owned();
        self.title = self.title.trim().to_owned();
        self.gateway = self.gateway.trim().to_owned();
        if self.title.is_empty() {
            return Err(ConfigError::EmptyTitle);
        }
        if self.gateway.is_empty() {
            return Err(ConfigError::EmptyGateway);
        }
        self.subtitle = clean_optional(&self.subtitle);
        self.username = clean_optional(&self.username);
        self.auth_group = clean_optional(&self.auth_group);
        self.background_image = clean_optional(&self.background_image);
        self.logo = clean_optional(&self.logo);
        self.password_ref = clean_optional(&self.password_ref);
        self.otp_ref = clean_optional(&self.otp_ref);
        self.server_cert_hash = clean_optional(&self.server_cert_hash);
        self.theme_color = self
            .theme_color
            .as_deref()
            .map(normalize_color)
            .transpose()?;
        self.background_color = self
            .background_color
            .as_deref()
            .map(normalize_color)
            .transpose()?;
        if let Some(reference) = &self.password_ref {
            validate_reference(reference)?;
        }
        if let Some(reference) = &self.otp_ref {
            validate_reference(reference)?;
        }
        if let Some(hash) = &self.server_cert_hash {
            validate_cert_hash(hash)?;
        }
        if let Some(name) = &self.background_image {
            validate_image_name(name)?;
        }
        if let Some(name) = &self.logo {
            validate_image_name(name)?;
        }
        Ok(())
    }
}

/// Accepts `#RRGGBB` (case-insensitive, `#` optional) and returns the
/// uppercase form with `#`.
pub fn normalize_color(input: &str) -> Result<String, ConfigError> {
    let input = input.trim();
    let hex = input.strip_prefix('#').unwrap_or(input);
    if hex.len() != HEX_DIGITS || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ConfigError::InvalidColor(input.to_owned()));
    }
    Ok(format!("#{}", hex.to_ascii_uppercase()))
}

/// Returns trimmed text, or `None` when nothing remains.
pub fn clean_optional(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|trimmed| !trimmed.is_empty())
        .map(ToOwned::to_owned)
}

/// 1Password secret references must name at least a vault and an item.
fn validate_reference(reference: &str) -> Result<(), ConfigError> {
    if crate::onepassword::is_secret_reference(reference) {
        Ok(())
    } else {
        Err(ConfigError::InvalidReference(reference.to_owned()))
    }
}

/// Accepts the three forms understood by OpenConnect `--servercert`.
fn validate_cert_hash(value: &str) -> Result<(), ConfigError> {
    let is_hex = |text: &str, len: usize| {
        text.len() == len && text.bytes().all(|byte| byte.is_ascii_hexdigit())
    };
    let valid = match value.split_once(':') {
        Some(("sha1", rest)) => is_hex(rest, 40),
        Some(("sha256", rest)) => is_hex(rest, 64),
        Some(("pin-sha256", rest)) => {
            rest.len() == 44 && rest.bytes().all(|byte| BASE64_CHARS.contains(&byte))
        }
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(ConfigError::InvalidCertHash(value.to_owned()))
    }
}

/// Image names are bare file names: no separators, no parent references.
fn validate_image_name(name: &str) -> Result<(), ConfigError> {
    let bare = Path::new(name)
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .is_some_and(|file_name| file_name == name);
    let valid =
        bare && name.len() <= MAX_IMAGE_NAME && !name.contains(['/', '\\']) && !name.contains("..");
    if valid {
        Ok(())
    } else {
        Err(ConfigError::InvalidImageName(name.to_owned()))
    }
}

fn encode(cache: &HashMap<String, JsonValue>) -> Result<Vec<u8>, BoxedError> {
    Ok(toml::to_string(cache)?.into_bytes())
}

fn decode(bytes: &[u8]) -> Result<HashMap<String, JsonValue>, BoxedError> {
    Ok(toml::from_slice(bytes)?)
}

fn build_store<R: Runtime>(app: &AppHandle<R>) -> Result<Arc<Store<R>>, ConfigError> {
    let store = app
        .store_builder(STORE_FILE)
        .serialize(encode)
        .deserialize(decode)
        .auto_save(Duration::from_millis(200))
        .build()?;
    Ok(store)
}

/// Reads the configuration, returning defaults when nothing is stored yet.
pub fn load<R: Runtime>(app: &AppHandle<R>) -> Result<AppConfig, ConfigError> {
    let store = build_store(app)?;
    let Some(value) = store.get(STORE_KEY) else {
        return Ok(AppConfig::default());
    };
    Ok(serde_json::from_value(value)?)
}

/// Validates and persists the configuration, then drops unreferenced images.
pub fn store<R: Runtime>(app: &AppHandle<R>, config: &mut AppConfig) -> Result<(), ConfigError> {
    config.normalize()?;
    let store = build_store(app)?;
    store.set(STORE_KEY, serde_json::to_value(&*config)?);
    store.save()?;
    prune_images(app, config)?;
    Ok(())
}

/// Absolute path of the directory that holds imported images.
pub fn images_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, ConfigError> {
    Ok(app.path().app_data_dir()?.join(IMAGES_DIR))
}

/// Copies an image chosen by the user into the images directory and returns
/// its file name.
pub fn import_image<R: Runtime>(app: &AppHandle<R>, source: &Path) -> Result<String, ConfigError> {
    let extension = source
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| ConfigError::UnsupportedImage("".to_owned()))?;
    if !IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        return Err(ConfigError::UnsupportedImage(extension));
    }
    let directory = images_dir(app)?;
    fs::create_dir_all(&directory)?;
    let name = format!("{}.{extension}", uuid::Uuid::new_v4());
    fs::copy(source, directory.join(&name))?;
    Ok(name)
}

/// Deletes image files that no profile references.
fn prune_images<R: Runtime>(app: &AppHandle<R>, config: &AppConfig) -> Result<(), ConfigError> {
    let entries = match fs::read_dir(images_dir(app)?) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let referenced = config.profile.iter().any(|profile| {
            profile.background_image.as_deref() == Some(name.as_str())
                || profile.logo.as_deref() == Some(name.as_str())
        });
        if !referenced && validate_image_name(&name).is_ok() {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile(id: &str) -> Profile {
        Profile {
            id: id.to_owned(),
            title: "HKU".to_owned(),
            gateway: "vpn2fa.hku.hk".to_owned(),
            password_ref: Some("op://Work/VPN-HKU/password".to_owned()),
            otp_ref: Some("op://Work/VPN-HKU/one-time password".to_owned()),
            theme_color: Some("#8EC63F".to_owned()),
            ..Profile::default()
        }
    }

    /// Serializes through the store's TOML codec and reads the result back.
    fn round_trip(config: &AppConfig) -> (String, AppConfig) {
        let mut cache = HashMap::new();
        cache.insert(STORE_KEY.to_owned(), serde_json::to_value(config).unwrap());
        let bytes = encode(&cache).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        let decoded = decode(&bytes).unwrap();
        let config = serde_json::from_value(decoded[STORE_KEY].clone()).unwrap();
        (text, config)
    }

    #[test]
    fn defaults_round_trip_through_toml() {
        let original = AppConfig::default();
        let (text, decoded) = round_trip(&original);
        assert_eq!(decoded, original);
        assert!(text.contains("[app.settings]"), "{text}");
    }

    #[test]
    fn profiles_serialize_as_toml_array_without_passwords() {
        let mut config = AppConfig::default();
        config.profile.push(sample_profile("a"));
        config.profile.push(sample_profile("b"));
        let (text, decoded) = round_trip(&config);
        assert_eq!(decoded, config);
        assert_eq!(text.matches("[[app.profile]]").count(), 2, "{text}");
        assert!(!text.contains("password ="), "{text}");
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let text = r#"
[app.settings]
socks5Port = 2080

[[app.profile]]
id = "p1"
title = "HKU"
gateway = "vpn2fa.hku.hk"
"#;
        let cache = decode(text.as_bytes()).unwrap();
        let config: AppConfig = serde_json::from_value(cache[STORE_KEY].clone()).unwrap();
        assert_eq!(config.settings.socks5_port, 2080);
        assert_eq!(config.settings.socks5_host, "127.0.0.1");
        assert_eq!(config.profile.len(), 1);
        assert_eq!(config.profile[0].password_ref, None);
    }

    #[test]
    fn empty_store_content_decodes_to_an_empty_map() {
        assert!(decode(b"").unwrap().is_empty());
    }

    #[test]
    fn normalize_rejects_invalid_input() {
        let bad_color = || Settings {
            accent_color: "#12G45Z".to_owned(),
            ..Settings::default()
        };
        assert!(matches!(
            bad_color().normalize(),
            Err(ConfigError::InvalidColor(_))
        ));

        let mut profile = sample_profile("a");
        profile.title = "  ".to_owned();
        assert!(matches!(profile.normalize(), Err(ConfigError::EmptyTitle)));

        let mut profile = sample_profile("a");
        profile.gateway = String::new();
        assert!(matches!(
            profile.normalize(),
            Err(ConfigError::EmptyGateway)
        ));

        let mut profile = sample_profile("a");
        profile.password_ref = Some("1password://Work/item".to_owned());
        assert!(matches!(
            profile.normalize(),
            Err(ConfigError::InvalidReference(_))
        ));

        for reference in ["op://Work", "op://Work/", "--account work"] {
            let mut profile = sample_profile("a");
            profile.otp_ref = Some(reference.to_owned());
            assert!(
                matches!(profile.normalize(), Err(ConfigError::InvalidReference(_))),
                "expected `{reference}` to be rejected"
            );
        }

        let mut profile = sample_profile("a");
        profile.server_cert_hash = Some("sha256:abc".to_owned());
        assert!(matches!(
            profile.normalize(),
            Err(ConfigError::InvalidCertHash(_))
        ));

        let mut settings = Settings {
            language: Some("fr".to_owned()),
            ..Settings::default()
        };
        assert!(matches!(
            settings.normalize(),
            Err(ConfigError::InvalidLanguage(_))
        ));

        let mut settings = Settings {
            socks5_port: 0,
            ..Settings::default()
        };
        assert!(matches!(
            settings.normalize(),
            Err(ConfigError::InvalidListenAddress)
        ));
    }

    #[test]
    fn normalize_trims_and_canonicalizes() {
        let mut profile = Profile {
            id: " id-1 ".to_owned(),
            title: "  HKU  ".to_owned(),
            gateway: " vpn2fa.hku.hk ".to_owned(),
            subtitle: Some("   ".to_owned()),
            theme_color: Some(" 8ec63f ".to_owned()),
            background_color: Some("#ffffff".to_owned()),
            server_cert_hash: Some(
                "pin-sha256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_owned(),
            ),
            ..sample_profile("a")
        };
        profile.normalize().unwrap();
        assert_eq!(profile.id, "id-1");
        assert_eq!(profile.title, "HKU");
        assert_eq!(profile.gateway, "vpn2fa.hku.hk");
        assert_eq!(profile.subtitle, None);
        assert_eq!(profile.theme_color.as_deref(), Some("#8EC63F"));
        assert_eq!(profile.background_color.as_deref(), Some("#FFFFFF"));
    }

    #[test]
    fn socks5_listen_uses_socket_notation() {
        assert_eq!(Settings::default().socks5_listen(), "127.0.0.1:1080");
        let listen = |host: &str| {
            Settings {
                socks5_host: host.to_owned(),
                ..Settings::default()
            }
            .socks5_listen()
        };
        assert_eq!(listen("::1"), "[::1]:1080");
        assert_eq!(listen("[::1]"), "[::1]:1080");
    }

    #[test]
    fn upsert_replaces_by_id_and_remove_reports_success() {
        let mut config = AppConfig::default();
        config.upsert(sample_profile("a"));
        config.upsert(sample_profile("b"));
        config.upsert(Profile {
            title: "Renamed".to_owned(),
            ..sample_profile("a")
        });
        assert_eq!(config.profile.len(), 2);
        assert_eq!(config.profile("a").unwrap().title, "Renamed");
        assert!(config.remove("b"));
        assert!(!config.remove("b"));
    }

    #[test]
    fn proxy_credentials_are_optional_but_come_as_a_pair() {
        // Neither is set: the proxy stays open.
        Settings::default().normalize().unwrap();

        // Both are set: the name is trimmed, the password keeps its spaces.
        let mut settings = Settings {
            socks5_user: Some(" alice ".to_owned()),
            socks5_password: Some(" s3cret ".to_owned()),
            ..Settings::default()
        };
        settings.normalize().unwrap();
        assert_eq!(settings.socks5_user.as_deref(), Some("alice"));
        assert_eq!(settings.socks5_password.as_deref(), Some(" s3cret "));

        // An empty password counts as unset, which leaves the pair incomplete.
        let mut settings = Settings {
            socks5_user: Some("alice".to_owned()),
            socks5_password: Some(String::new()),
            ..Settings::default()
        };
        assert!(matches!(
            settings.normalize(),
            Err(ConfigError::IncompleteProxyAuth)
        ));

        let mut settings = Settings {
            socks5_user: Some("   ".to_owned()),
            socks5_password: Some("s3cret".to_owned()),
            ..Settings::default()
        };
        assert!(matches!(
            settings.normalize(),
            Err(ConfigError::IncompleteProxyAuth)
        ));

        let mut settings = Settings {
            socks5_user: Some("a".repeat(256)),
            socks5_password: Some("s3cret".to_owned()),
            ..Settings::default()
        };
        assert!(matches!(
            settings.normalize(),
            Err(ConfigError::ProxyCredentialTooLong)
        ));
    }

    #[test]
    fn proxy_credentials_round_trip_and_stay_absent_when_unset() {
        let mut config = AppConfig::default();
        let (text, _) = round_trip(&config);
        assert!(!text.contains("socks5User") && !text.contains("socks5Password"));

        config.settings.socks5_user = Some("alice".to_owned());
        config.settings.socks5_password = Some("s3cret".to_owned());
        let (text, decoded) = round_trip(&config);
        assert!(text.contains("socks5User = \"alice\""), "{text}");
        assert!(text.contains("socks5Password = \"s3cret\""), "{text}");
        assert_eq!(decoded, config);
    }

    #[test]
    fn closing_to_the_tray_is_on_by_default_and_round_trips() {
        assert!(Settings::default().close_to_tray);

        // A file written before the setting existed keeps the default.
        let cache = decode(b"[app.settings]\nsocks5Port = 2080\n").unwrap();
        let config: AppConfig = serde_json::from_value(cache[STORE_KEY].clone()).unwrap();
        assert!(config.settings.close_to_tray);

        let mut config = AppConfig::default();
        config.settings.close_to_tray = false;
        let (text, decoded) = round_trip(&config);
        assert!(text.contains("closeToTray = false"), "{text}");
        assert_eq!(decoded, config);
    }

    #[test]
    fn image_name_must_stay_inside_the_directory() {
        assert!(validate_image_name("logo-1234.png").is_ok());
        for name in [
            "",
            "../a.png",
            "dir/a.png",
            "dir\\a.png",
            "..",
            "a/../b.png",
        ] {
            assert!(
                validate_image_name(name).is_err(),
                "expected `{name}` to be rejected"
            );
        }
    }
}
