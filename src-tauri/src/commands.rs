//! Tauri commands: the interface's only entry points into the backend.
//!
//! Commands return the updated configuration so the interface does not need
//! a second round trip after every change.

use std::{path::Path, sync::Arc};

use serde::Serialize;
use tauri::{Manager, State};

use crate::config::{self, AppConfig, ConfigError, Profile, Settings};
use crate::onepassword::{OpCli, OpError};
use crate::tray::{self, TrayText};
use crate::vpn::{AuthFormReply, Phase, StateEvent, Vpn, VpnError, auth::AuthError};

/// Result of looking for the 1Password CLI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OpStatus {
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[tauri::command]
pub fn get_config(app: tauri::AppHandle) -> Result<AppConfig, ConfigError> {
    config::load(&app)
}

/// Creates a profile (empty `id`) or replaces the one with the same `id`.
#[tauri::command]
pub fn save_profile(app: tauri::AppHandle, mut profile: Profile) -> Result<AppConfig, ConfigError> {
    if profile.id.trim().is_empty() {
        profile.id = uuid::Uuid::new_v4().to_string();
    }
    let mut config = config::load(&app)?;
    config.upsert(profile);
    config::store(&app, &mut config)?;
    tray::refresh(&app);
    Ok(config)
}

#[tauri::command]
pub fn delete_profile(
    app: tauri::AppHandle,
    vpn: State<'_, Arc<Vpn>>,
    profile_id: String,
) -> Result<AppConfig, ConfigError> {
    let active = vpn.state().is_some_and(|state| {
        state.profile_id.as_deref() == Some(profile_id.as_str())
            && matches!(state.phase, Phase::Connecting | Phase::Connected)
    });
    if active {
        return Err(ConfigError::ProfileInUse);
    }
    let mut config = config::load(&app)?;
    if !config.remove(&profile_id) {
        return Err(ConfigError::NotFound);
    }
    config::store(&app, &mut config)?;
    tray::refresh(&app);
    Ok(config)
}

#[tauri::command]
pub fn save_settings(app: tauri::AppHandle, settings: Settings) -> Result<AppConfig, ConfigError> {
    let mut config = config::load(&app)?;
    config.settings = settings;
    config::store(&app, &mut config)?;
    Ok(config)
}

/// Copies an image the user chose into the app's data directory.
#[tauri::command]
pub fn import_image(app: tauri::AppHandle, source: String) -> Result<String, ConfigError> {
    config::import_image(&app, Path::new(&source))
}

/// Directory the interface builds asset URLs from.
#[tauri::command]
pub fn images_dir(app: tauri::AppHandle) -> Result<String, ConfigError> {
    Ok(config::images_dir(&app)?.to_string_lossy().into_owned())
}

/// Whether the 1Password CLI is installed. It may prompt nothing.
#[tauri::command]
pub async fn op_status() -> Result<OpStatus, OpError> {
    tauri::async_runtime::spawn_blocking(|| match OpCli::detect() {
        Some(cli) => Ok(OpStatus {
            installed: true,
            version: Some(cli.version()?),
        }),
        None => Ok(OpStatus {
            installed: false,
            version: None,
        }),
    })
    .await
    .map_err(|error| OpError::Failed(-1, error.to_string()))?
}

/// Checks that a secret reference can be read. The value itself is not
/// returned. The 1Password desktop app may ask the user to confirm first.
#[tauri::command]
pub async fn op_verify(reference: String, otp: bool) -> Result<(), OpError> {
    let value = tauri::async_runtime::spawn_blocking(move || {
        let cli = OpCli::detect().ok_or(OpError::NotInstalled)?;
        cli.read(&reference, otp)
    })
    .await
    .map_err(|error| OpError::Failed(-1, error.to_string()))??;
    if value.is_empty() {
        return Err(OpError::Failed(
            -1,
            "the reference returned an empty value".to_owned(),
        ));
    }
    Ok(())
}

#[tauri::command]
pub fn connect(app: tauri::AppHandle, profile_id: String) -> Result<(), VpnError> {
    connect_profile(&app, &profile_id)
}

/// Starts connecting a profile in the background, from the window or from
/// the tray menu.
pub fn connect_profile(app: &tauri::AppHandle, profile_id: &str) -> Result<(), VpnError> {
    let config = config::load(app).map_err(|error| VpnError::Config(error.to_string()))?;
    let profile = config
        .profile(profile_id)
        .cloned()
        .ok_or(VpnError::NotFound)?;
    let vpn = app.state::<Arc<Vpn>>();
    vpn.connect(
        profile,
        crate::vpn::ProxyConfig::from_settings(&config.settings),
    )
}

#[tauri::command]
pub fn disconnect(vpn: State<'_, Arc<Vpn>>) {
    vpn.disconnect();
}

#[tauri::command]
pub fn vpn_state(vpn: State<'_, Arc<Vpn>>) -> Option<StateEvent> {
    vpn.state()
}

#[tauri::command]
pub fn submit_auth(vpn: State<'_, Arc<Vpn>>, reply: AuthFormReply) -> Result<(), AuthError> {
    vpn.auth().submit(reply)
}

#[tauri::command]
pub fn cancel_auth(vpn: State<'_, Arc<Vpn>>) {
    vpn.auth().cancel();
}

/// Hands the tray menu its wording in the language on screen.
#[tauri::command]
pub fn set_tray_text(app: tauri::AppHandle, text: TrayText) {
    tray::set_text(&app, text);
}
