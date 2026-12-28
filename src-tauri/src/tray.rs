//! System tray.
//!
//! ```text
//!   setup ──▶ tray icon ── menu event ──▶ reveal / connect / disconnect / exit
//!     │                       ▲
//!     │                       │ text, checked, enabled, picture
//!     │    yacc:state ──▶ refresh ◀── save_profile, delete_profile, set_tray_text
//!     └── yacc:auth-form ──▶ reveal
//! ```
//!
//! The menu is built once. On Linux it cannot be replaced afterwards, only
//! changed, so its items are kept and updated in place. Which profile holds
//! the tunnel is shown by a check mark; the items need no other wording than
//! the titles the user chose and four phrases the interface translates.
//!
//! The picture of the icon has three forms: no badge, an amber one while an
//! attempt is under way, a green one while the tunnel is up.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Deserialize;
use tauri::{
    App, AppHandle, Listener, Manager, Wry,
    menu::{MenuEvent, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use crate::config::{self, Profile};
use crate::vpn::{self, Phase, StateEvent, Vpn};

/// The menu types take the runtime; the tray uses the default one.
type Menu = tauri::menu::Menu<Wry>;
type MenuItem = tauri::menu::MenuItem<Wry>;
type CheckMenuItem = tauri::menu::CheckMenuItem<Wry>;

/// Label of the window in `tauri.conf.json`, which sets none.
const MAIN_WINDOW: &str = "main";
/// Ids of the tray icon and of its fixed items. A profile's item has the
/// profile's id.
const TRAY_ID: &str = "main";
const SHOW: &str = "tray-show";
const STOP: &str = "tray-stop";
const QUIT: &str = "tray-quit";
/// Where the profile items start in the menu, between two separators.
const PROFILES_AT: usize = 2;

/// Name in the tooltip. It is the application's, not text to translate.
const APP_NAME: &str = "Yet Another Cisco Connect";

/// Wording of the menu, translated by the interface. It arrives in the
/// language on screen through `set_tray_text`; the defaults cover the time
/// before that.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayText {
    pub show: String,
    pub disconnect: String,
    pub cancel: String,
    pub quit: String,
}

impl Default for TrayText {
    fn default() -> Self {
        Self {
            show: "Show window".to_owned(),
            disconnect: "Disconnect".to_owned(),
            cancel: "Cancel".to_owned(),
            quit: "Quit".to_owned(),
        }
    }
}

/// Which of the three pictures the icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Icon {
    Idle,
    Connecting,
    Connected,
}

/// What changes while the application runs.
struct Inner {
    text: TrayText,
    /// One item per profile, in the order of the menu.
    profiles: Vec<(String, CheckMenuItem)>,
    /// The picture shown now, so that it is replaced only when it changes.
    icon: Icon,
}

/// The menu behind the tray icon. It is managed only when the icon exists.
pub struct Tray {
    menu: Menu,
    show: MenuItem,
    stop: MenuItem,
    quit: MenuItem,
    inner: Mutex<Inner>,
}

/// Creates the tray icon and subscribes to what changes its menu. Without a
/// tray the application keeps running: closing the window then ends it.
pub fn setup(app: &mut App) {
    let tray = match menu(app) {
        Ok(tray) => tray,
        Err(error) => {
            eprintln!("the system tray is not available: {error}");
            return;
        }
    };
    let built = TrayIconBuilder::<tauri::Wry>::with_id(TRAY_ID)
        .icon(tauri::include_image!("icons/tray-idle.png"))
        .tooltip(APP_NAME)
        .menu(&tray.menu)
        // A left click shows the window instead of the menu. Whether the
        // desktop passes a left click on is up to its tray host.
        .show_menu_on_left_click(false)
        .on_menu_event(handle_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reveal(tray.app_handle());
            }
        })
        .build(app);
    if let Err(error) = built {
        eprintln!("the system tray is not available: {error}");
        return;
    }
    app.manage(tray);

    let on_state = app.handle().clone();
    app.listen(vpn::EVENT_STATE, move |_| refresh(&on_state));
    // A form needs input. The window may be hidden in the tray or show
    // another screen.
    let on_form = app.handle().clone();
    app.listen(vpn::auth::EVENT_AUTH_FORM, move |_| reveal(&on_form));
    refresh(app.handle());
}

/// The menu with its fixed items: show, two separators around the place of
/// the profiles, stop, quit.
fn menu(app: &mut App) -> tauri::Result<Tray> {
    let text = TrayText::default();
    let show = MenuItem::with_id(app, SHOW, &text.show, true, None::<&str>)?;
    let stop = MenuItem::with_id(app, STOP, &text.disconnect, false, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT, &text.quit, true, None::<&str>)?;
    let items: [&dyn tauri::menu::IsMenuItem<Wry>; 5] = [
        &show,
        &PredefinedMenuItem::separator(app)?,
        &PredefinedMenuItem::separator(app)?,
        &stop,
        &quit,
    ];
    Ok(Tray {
        menu: Menu::with_items(app, &items)?,
        show,
        stop,
        quit,
        inner: Mutex::new(Inner {
            text,
            profiles: Vec::new(),
            icon: Icon::Idle,
        }),
    })
}

/// Takes the wording of the interface and applies it.
pub fn set_text(app: &AppHandle, text: TrayText) {
    let Some(tray) = app.try_state::<Tray>() else {
        return;
    };
    let state = connection_state(app);
    let mut inner = lock(&tray.inner);
    inner.text = text;
    let _ = tray.show.set_text(&inner.text.show);
    let _ = tray.quit.set_text(&inner.text.quit);
    let _ = tray.stop.set_text(stop_label(state.as_ref(), &inner.text));
}

/// Brings the menu and the picture in line with the profiles and the
/// connection state.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.try_state::<Tray>() else {
        return;
    };
    let Ok(config) = config::load(app) else {
        return;
    };
    let state = connection_state(app);
    let mut inner = lock(&tray.inner);
    tray.set_profiles(&mut inner, &config.profile);
    let active = active_profile(state.as_ref());
    for (id, item) in &inner.profiles {
        let _ = item.set_checked(active == Some(id.as_str()));
        // Only one tunnel exists, so the others wait.
        let _ = item.set_enabled(active.is_none());
    }
    let _ = tray.stop.set_enabled(active.is_some());
    let _ = tray.stop.set_text(stop_label(state.as_ref(), &inner.text));
    // The picture goes with the state. It is set when it changes, not on
    // every refresh.
    let icon = icon_for(state.as_ref());
    if inner.icon != icon && set_icon(app, icon) {
        inner.icon = icon;
    }
}

/// Shows the main window and brings it to the front.
pub fn reveal(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Whether closing the window should only hide it: the setting is on, the
/// tray icon exists, and the desktop has a host that shows it. Otherwise the
/// window would disappear with no way back.
pub fn hides_on_close(app: &AppHandle) -> bool {
    app.tray_by_id(TRAY_ID).is_some()
        && config::load(app).is_ok_and(|config| config.settings.close_to_tray)
        && host_present()
}

/// Asks the session bus for a StatusNotifierItem host. Without a bus, or
/// without the watcher, the answer is no. A watcher that does not answer
/// holds the close for at most the bus timeout, 25 seconds.
#[cfg(target_os = "linux")]
fn host_present() -> bool {
    use zbus::blocking::{Connection, Proxy};

    const WATCHER: (&str, &str, &str) = (
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
    );
    let Ok(connection) = Connection::session() else {
        return false;
    };
    let Ok(watcher) = Proxy::new(&connection, WATCHER.0, WATCHER.1, WATCHER.2) else {
        return false;
    };
    watcher
        .get_property::<bool>("IsStatusNotifierHostRegistered")
        .unwrap_or(false)
}

/// Only Linux uses the StatusNotifierItem protocol; elsewhere the icon is
/// shown by the system.
#[cfg(not(target_os = "linux"))]
fn host_present() -> bool {
    true
}

fn handle_menu_event(app: &AppHandle, event: MenuEvent) {
    let vpn = app.try_state::<Arc<Vpn>>();
    match event.id().as_ref() {
        SHOW => reveal(app),
        STOP => {
            if let Some(vpn) = vpn {
                vpn.disconnect();
            }
        }
        QUIT => app.exit(0),
        // The window shows the progress and whatever the gateway asks for.
        id => {
            reveal(app);
            if let Err(error) = crate::commands::connect_profile(app, id) {
                eprintln!("the tray could not connect: {error}");
            }
        }
    }
}

fn connection_state(app: &AppHandle) -> Option<StateEvent> {
    app.try_state::<Arc<Vpn>>()
        .as_ref()
        .and_then(|vpn| vpn.state())
}

impl Tray {
    /// Keeps the profile items while the list is the same, so that a
    /// renamed title does not rebuild the menu; otherwise replaces them in
    /// their place.
    fn set_profiles(&self, inner: &mut Inner, profiles: &[Profile]) {
        let existing = inner.profiles.iter().map(|(id, _)| id.as_str());
        if same_ids(existing, profiles) {
            for ((_, item), profile) in inner.profiles.iter().zip(profiles) {
                let _ = item.set_text(&profile.title);
            }
            return;
        }
        for (_, item) in inner.profiles.drain(..) {
            let _ = self.menu.remove(&item);
        }
        for (index, profile) in profiles.iter().enumerate() {
            let item = CheckMenuItem::with_id(
                self.menu.app_handle(),
                profile.id.clone(),
                &profile.title,
                true,
                false,
                None::<&str>,
            );
            let Ok(item) = item else {
                continue;
            };
            let _ = self.menu.insert(&item, PROFILES_AT + index);
            inner.profiles.push((profile.id.clone(), item));
        }
    }
}

/// The profile that is connecting or connected, if any. A failed attempt
/// names its profile but holds no tunnel.
fn active_profile(state: Option<&StateEvent>) -> Option<&str> {
    state
        .filter(|state| matches!(state.phase, Phase::Connecting | Phase::Connected))
        .and_then(|state| state.profile_id.as_deref())
}

/// The picture for a connection state: the tunnel is up, an attempt is under
/// way, or neither.
fn icon_for(state: Option<&StateEvent>) -> Icon {
    match state.map(|state| state.phase) {
        Some(Phase::Connected) => Icon::Connected,
        Some(Phase::Connecting) => Icon::Connecting,
        _ => Icon::Idle,
    }
}

/// Shows the picture of a state on the tray icon. Whether it succeeded; a
/// failure is then tried again on the next refresh.
fn set_icon(app: &AppHandle, icon: Icon) -> bool {
    let picture = match icon {
        Icon::Idle => tauri::include_image!("icons/tray-idle.png"),
        Icon::Connecting => tauri::include_image!("icons/tray-connecting.png"),
        Icon::Connected => tauri::include_image!("icons/tray-connected.png"),
    };
    app.tray_by_id(TRAY_ID)
        .is_some_and(|handle| handle.set_icon(Some(picture)).is_ok())
}

/// What the stop item ends: the attempt under way, or the connection.
fn stop_label<'a>(state: Option<&StateEvent>, text: &'a TrayText) -> &'a str {
    match state.map(|state| state.phase) {
        Some(Phase::Connecting) => &text.cancel,
        _ => &text.disconnect,
    }
}

/// Whether the menu already holds exactly these profiles, in this order.
fn same_ids<'a>(existing: impl ExactSizeIterator<Item = &'a str>, profiles: &[Profile]) -> bool {
    existing.len() == profiles.len()
        && existing
            .zip(profiles)
            .all(|(id, profile)| id == profile.id)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(phase: Phase, profile_id: Option<&str>) -> StateEvent {
        StateEvent {
            phase,
            profile_id: profile_id.map(str::to_owned),
            message: None,
        }
    }

    fn profiles(ids: &[&str]) -> Vec<Profile> {
        ids.iter()
            .map(|id| Profile {
                id: (*id).to_owned(),
                ..Profile::default()
            })
            .collect()
    }

    /// The ids of the menu items a profile list would produce.
    fn ids(profiles: &[Profile]) -> impl ExactSizeIterator<Item = &str> {
        profiles.iter().map(|profile| profile.id.as_str())
    }

    #[test]
    fn only_a_live_connection_has_an_active_profile() {
        assert_eq!(active_profile(None), None);
        for phase in [Phase::Connecting, Phase::Connected] {
            assert_eq!(
                active_profile(Some(&event(phase, Some("a")))),
                Some("a"),
                "{phase:?} holds the tunnel"
            );
        }
        for phase in [Phase::Error, Phase::Disconnected] {
            assert_eq!(
                active_profile(Some(&event(phase, Some("a")))),
                None,
                "{phase:?} holds no tunnel"
            );
        }
    }

    #[test]
    fn the_stop_item_names_what_it_ends() {
        let text = TrayText::default();
        let connecting = event(Phase::Connecting, Some("a"));
        assert_eq!(stop_label(Some(&connecting), &text), text.cancel);
        let connected = event(Phase::Connected, Some("a"));
        assert_eq!(stop_label(Some(&connected), &text), text.disconnect);
        assert_eq!(stop_label(None, &text), text.disconnect);
    }

    #[test]
    fn the_text_carries_the_frontend_field_names() {
        let text: TrayText =
            serde_json::from_str(r#"{"show":"Show","disconnect":"Bye","cancel":"Stop","quit":"Exit"}"#)
                .unwrap();
        assert_eq!(
            text,
            TrayText {
                show: "Show".to_owned(),
                disconnect: "Bye".to_owned(),
                cancel: "Stop".to_owned(),
                quit: "Exit".to_owned(),
            }
        );
    }

    #[test]
    fn the_profile_items_are_kept_while_the_ids_do_not_change() {
        let two = profiles(&["a", "b"]);
        assert!(same_ids(ids(&two), &two));
        assert!(!same_ids(ids(&two), &profiles(&["b", "a"])), "order counts");
        assert!(!same_ids(ids(&two), &profiles(&["a"])));
        assert!(!same_ids(ids(&profiles(&["a"])), &two));
        assert!(same_ids([].into_iter(), &[]));
    }

    #[test]
    fn the_icon_follows_the_connection_state() {
        assert_eq!(icon_for(None), Icon::Idle);
        for phase in [Phase::Disconnected, Phase::Error] {
            assert_eq!(
                icon_for(Some(&event(phase, Some("a")))),
                Icon::Idle,
                "{phase:?} holds no tunnel"
            );
        }
        let connecting = event(Phase::Connecting, Some("a"));
        assert_eq!(icon_for(Some(&connecting)), Icon::Connecting);
        let connected = event(Phase::Connected, Some("a"));
        assert_eq!(icon_for(Some(&connected)), Icon::Connected);
    }
}
