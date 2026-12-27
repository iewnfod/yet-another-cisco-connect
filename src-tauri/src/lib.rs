//! Backend of Yet Another Cisco Connect.
//!
//! ```text
//!   commands ──▶ config (TOML store)   onepassword (op CLI)
//!           └─▶ vpn ──▶ anyconnect (OpenConnect) ── socketpair ──▶ stack (smoltcp)
//!                 └─▶ proxy (SOCKS5) ────────────────────────────────▶ stack
//! ```
//!
//! The process runs as a normal user: no TUN device, no routes, no DNS
//! changes. Only the local SOCKS5 listener is visible to other applications.

mod commands;
mod config;
mod onepassword;
mod proxy;
mod stack;
#[cfg(test)]
mod testsupport;
mod vpn;

use std::sync::Arc;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .setup(|app| {
            app.manage(Arc::new(vpn::Vpn::new(app.handle().clone())));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_config,
            commands::save_profile,
            commands::delete_profile,
            commands::save_settings,
            commands::import_image,
            commands::images_dir,
            commands::op_status,
            commands::op_verify,
            commands::connect,
            commands::disconnect,
            commands::vpn_state,
            commands::submit_auth,
            commands::cancel_auth,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
