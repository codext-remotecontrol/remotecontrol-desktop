use parking_lot::Mutex;
use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::commands::BackendState;
use crate::types::{AppState, Language, SessionCommand};
use crate::windows;

const TRAY_ID: &str = "main";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    En,
    De,
}

impl Lang {
    fn resolve(language: Language) -> Self {
        match language {
            Language::En => Lang::En,
            Language::De => Lang::De,
            Language::System => {
                let locale = sys_locale::get_locale()
                    .or_else(|| std::env::var("LANG").ok())
                    .unwrap_or_default();
                if locale.to_lowercase().starts_with("de") {
                    Lang::De
                } else {
                    Lang::En
                }
            }
        }
    }
}

struct Labels {
    copy_id: &'static str,
    open: &'static str,
    disconnect: &'static str,
    controlling: &'static str,
    developer: &'static str,
    simulate_incoming: &'static str,
    simulate_host: &'static str,
    relay_outage: &'static str,
    relay_restore: &'static str,
    reset_permissions: &'static str,
    quit: &'static str,
}

fn labels(lang: Lang) -> Labels {
    match lang {
        Lang::En => Labels {
            copy_id: "Copy ID",
            open: "Open RemoteControl",
            disconnect: "Disconnect",
            controlling: "is controlling this computer",
            developer: "Developer",
            simulate_incoming: "Simulate incoming request",
            simulate_host: "Simulate host session",
            relay_outage: "Simulate relay outage",
            relay_restore: "Restore relay",
            reset_permissions: "Reset permissions",
            quit: "Quit RemoteControl",
        },
        Lang::De => Labels {
            copy_id: "ID kopieren",
            open: "RemoteControl öffnen",
            disconnect: "Trennen",
            controlling: "steuert diesen Computer",
            developer: "Entwickler",
            simulate_incoming: "Eingehende Anfrage simulieren",
            simulate_host: "Host-Sitzung simulieren",
            relay_outage: "Relay-Ausfall simulieren",
            relay_restore: "Relay wiederherstellen",
            reset_permissions: "Berechtigungen zurücksetzen",
            quit: "RemoteControl beenden",
        },
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    Item {
        id: String,
        label: String,
        enabled: bool,
    },
    Separator,
    Submenu {
        label: String,
        items: Vec<(String, String)>,
    },
}

fn item(id: impl Into<String>, label: impl Into<String>) -> Entry {
    Entry::Item {
        id: id.into(),
        label: label.into(),
        enabled: true,
    }
}

pub struct TrayState {
    inner: Mutex<TrayInner>,
}

struct TrayInner {
    lang: Lang,
    developer: bool,
    state: Option<AppState>,
    built: Option<Vec<Entry>>,
}

fn model(t: &TrayInner) -> Vec<Entry> {
    let l = labels(t.lang);
    let mut entries = Vec::new();
    let id = t
        .state
        .as_ref()
        .map(|s| rc_proto::id::format_id(&s.device_id))
        .unwrap_or_else(|| "...".into());
    entries.push(Entry::Item {
        id: "device-id".into(),
        label: format!("ID {id}"),
        enabled: false,
    });
    entries.push(item("copy-id", l.copy_id));
    entries.push(item("open", l.open));
    entries.push(Entry::Separator);
    if let Some(state) = &t.state {
        for v in &state.viewer_sessions {
            entries.push(item(
                format!("viewer:{}", v.session_id),
                format!("{} - {}", v.name, l.disconnect),
            ));
        }
        for h in &state.host_sessions {
            entries.push(item(
                format!("host:{}", h.session_id),
                format!("{} {} - {}", h.viewer_name, l.controlling, l.disconnect),
            ));
        }
        if !state.viewer_sessions.is_empty() || !state.host_sessions.is_empty() {
            entries.push(Entry::Separator);
        }
    }
    if t.developer {
        entries.push(Entry::Submenu {
            label: l.developer.into(),
            items: vec![
                ("dev:incoming".into(), l.simulate_incoming.into()),
                ("dev:host-session".into(), l.simulate_host.into()),
                ("dev:relay-offline".into(), l.relay_outage.into()),
                ("dev:relay-online".into(), l.relay_restore.into()),
                ("dev:permissions-denied".into(), l.reset_permissions.into()),
            ],
        });
        entries.push(Entry::Separator);
    }
    entries.push(item("quit", l.quit));
    entries
}

fn build_menu(app: &AppHandle, entries: &[Entry]) -> tauri::Result<Menu<Wry>> {
    let mut owned: Vec<Box<dyn IsMenuItem<Wry>>> = Vec::new();
    for entry in entries {
        match entry {
            Entry::Item { id, label, enabled } => {
                owned.push(Box::new(MenuItem::with_id(
                    app,
                    id,
                    label,
                    *enabled,
                    None::<&str>,
                )?));
            }
            Entry::Separator => owned.push(Box::new(PredefinedMenuItem::separator(app)?)),
            Entry::Submenu { label, items } => {
                let children = items
                    .iter()
                    .map(|(id, label)| MenuItem::with_id(app, id, label, true, None::<&str>))
                    .collect::<tauri::Result<Vec<_>>>()?;
                let refs: Vec<&dyn IsMenuItem<Wry>> =
                    children.iter().map(|c| c as &dyn IsMenuItem<Wry>).collect();
                owned.push(Box::new(Submenu::with_items(app, label, true, &refs)?));
            }
        }
    }
    let refs: Vec<&dyn IsMenuItem<Wry>> = owned.iter().map(|b| b.as_ref()).collect();
    Menu::with_items(app, &refs)
}

fn tray_icon() -> tauri::Result<Image<'static>> {
    #[cfg(target_os = "macos")]
    let bytes: &[u8] = include_bytes!("../icons/tray-template@2x.png");
    #[cfg(not(target_os = "macos"))]
    let bytes: &[u8] = include_bytes!("../icons/tray.png");
    Image::from_bytes(bytes)
}

pub fn init(
    app: &AppHandle,
    state: Option<AppState>,
    language: Language,
    developer: bool,
) -> tauri::Result<()> {
    let inner = TrayInner {
        lang: Lang::resolve(language),
        developer,
        state,
        built: None,
    };
    let entries = model(&inner);
    let menu = build_menu(app, &entries)?;
    app.manage(TrayState {
        inner: Mutex::new(TrayInner {
            built: Some(entries),
            ..inner
        }),
    });

    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("RemoteControl")
        .menu(&menu)
        .on_menu_event(on_menu_event);
    #[cfg(target_os = "macos")]
    let builder = builder.icon_templated(tray_icon()?);
    #[cfg(not(target_os = "macos"))]
    let builder = builder
        .icon(tray_icon()?)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                windows::show_main(tray.app_handle());
            }
        });
    builder.build(app)?;
    Ok(())
}

fn refresh(app: &AppHandle, change: impl FnOnce(&mut TrayInner)) {
    let Some(tray_state) = app.try_state::<TrayState>() else {
        return;
    };
    let entries = {
        let mut inner = tray_state.inner.lock();
        change(&mut inner);
        let entries = model(&inner);
        if inner.built.as_ref() == Some(&entries) {
            return;
        }
        inner.built = Some(entries.clone());
        entries
    };
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(tray) = handle.tray_by_id(TRAY_ID) else {
            return;
        };
        match build_menu(&handle, &entries) {
            Ok(menu) => {
                let _ = tray.set_menu(Some(menu));
            }
            Err(e) => tracing::warn!("could not rebuild the tray menu: {e}"),
        }
    });
}

pub fn update_state(app: &AppHandle, state: &AppState) {
    let state = state.clone();
    refresh(app, move |t| t.state = Some(state));
}

pub fn current_language(app: &AppHandle) -> Language {
    match app.try_state::<TrayState>().map(|t| t.inner.lock().lang) {
        Some(Lang::De) => Language::De,
        _ => Language::En,
    }
}

pub fn set_language(app: &AppHandle, language: Language) {
    refresh(app, move |t| t.lang = Lang::resolve(language));
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref();
    match id {
        "open" => windows::show_main(app),
        "quit" => {
            crate::QUIT.store(true, std::sync::atomic::Ordering::Relaxed);
            app.exit(0)
        }
        "copy-id" => {
            let device_id = app
                .try_state::<TrayState>()
                .and_then(|t| t.inner.lock().state.as_ref().map(|s| s.device_id.clone()));
            if let Some(device_id) = device_id {
                let _ = app.clipboard().write_text(device_id);
            }
        }
        _ => {
            let Some(backend) = app.try_state::<BackendState>().map(|s| s.inner().clone()) else {
                return;
            };
            let id = id.to_string();
            tauri::async_runtime::spawn(async move {
                let result = if let Some(sid) = id.strip_prefix("viewer:") {
                    backend
                        .session_command(sid.to_string(), SessionCommand::Disconnect)
                        .await
                } else if let Some(sid) = id.strip_prefix("host:") {
                    backend.host_session_disconnect(sid.to_string()).await
                } else if let Some(action) = id.strip_prefix("dev:") {
                    backend.debug_action(action).await
                } else {
                    Ok(())
                };
                if let Err(e) = result {
                    tracing::warn!("tray action {id} failed: {e}");
                }
            });
        }
    }
}
