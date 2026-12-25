use crate::{locale, notes::Desktop, sync};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};
use tauri::{
    menu::{Menu, MenuItem},
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    language: String,
    keys: [String; 4],
    #[serde(skip_deserializing)]
    failed: Vec<usize>,
    /// 다른 PC에서 메모 받기. 기본으로 꺼져 있다.
    #[serde(default)]
    pub receive: bool,
}

impl Settings {
    pub fn load(local: Option<&Path>) -> anyhow::Result<Self> {
        if let Some(path) = local.map(|p| p.join("settings.json")) {
            if path.try_exists()? {
                let saved: Self = serde_json::from_slice(&fs::read(path)?)?;
                anyhow::ensure!(saved.valid());
                return Ok(saved);
            }
        }
        Ok(Self {
            language: if sys_locale::get_locale()
                .unwrap_or_default()
                .starts_with("ko")
            {
                "ko"
            } else {
                "en"
            }
            .into(),
            keys: ["N", "M", "F", "E"].map(String::from),
            failed: vec![],
            receive: false,
        })
    }

    pub fn messages(&self) -> BTreeMap<&'static str, String> {
        locale::messages(&self.language)
    }

    fn valid(&self) -> bool {
        matches!(self.language.as_str(), "ko" | "en")
            && self
                .keys
                .iter()
                .all(|k| k.len() == 1 && k.as_bytes()[0].is_ascii_uppercase())
    }

    fn register(&mut self, app: &AppHandle) {
        let shortcuts = app.global_shortcut();
        self.failed.clear();
        if shortcuts.unregister_all().is_err() {
            self.failed = vec![0, 1, 2];
            return;
        }
        for (i, key) in self.keys[..3].iter().enumerate() {
            let combo = format!("CmdOrCtrl+Alt+{key}");
            if self.keys[..i].contains(key)
                || shortcuts
                    .on_shortcut(combo.as_str(), move |app, _, event| {
                        if event.state == ShortcutState::Pressed {
                            crate::defer(app, move |app| match i {
                                0 => crate::create(app),
                                1 => crate::toggle_all(app),
                                _ => panel(app, "manager"),
                            });
                        }
                    })
                    .is_err()
            {
                self.failed.push(i);
            }
        }
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn dak_fold_key(key: u8);
            }
            unsafe { dak_fold_key(self.keys[3].as_bytes()[0].to_ascii_lowercase()) };
        }
        #[cfg(windows)]
        crate::tile_windows::set_fold_key(self.keys[3].as_bytes()[0].to_ascii_lowercase());
        #[cfg(target_os = "linux")]
        crate::tile_linux::set_fold_key(self.keys[3].as_bytes()[0].to_ascii_lowercase());
    }
}

pub fn panel(app: &AppHandle, kind: &str) -> tauri::Result<()> {
    if kind == "manager" {
        sync::scan_now(app);
    }
    if let Some(win) = app.get_webview_window(kind) {
        win.unminimize()?;
        win.show()?;
        win.set_focus()?;
        return win.emit("focus-panel", ());
    }
    let settings = app.state::<Desktop>().settings.lock().unwrap().clone();
    let (w, h) = if kind == "manager" {
        (760., 530.)
    } else {
        (440., 410.)
    };
    let builder = WebviewWindowBuilder::new(app, kind, WebviewUrl::default())
        .title(&settings.messages()[kind])
        .inner_size(w, h)
        .min_inner_size(380., 320.)
        .visible(false);
    #[cfg(target_os = "linux")]
    let builder = crate::with_shared_web_process(app, builder);
    builder.build()?;
    Ok(())
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<Desktop>();
    let messages = state.settings.lock().unwrap().messages();
    let menu = Menu::new(app)?;
    let mut items = Vec::new();
    for id in ["new", "show", "hide-all", "manager", "settings", "quit"] {
        let item = MenuItem::with_id(app, id, &messages[id], true, None::<&str>)?;
        menu.append(&item)?;
        items.push(item);
    }
    tauri::tray::TrayIconBuilder::new()
        .icon(app.default_window_icon().unwrap().clone())
        .menu(&menu)
        .on_menu_event(|app, event| {
            let id = event.id.as_ref().to_string();
            crate::defer(app, move |app| match id.as_str() {
                "new" => crate::create(app),
                "show" => crate::show_all(app),
                "hide-all" => crate::hide_all(app),
                "manager" | "settings" => panel(app, &id),
                "quit" => {
                    app.exit(0);
                    Ok(())
                }
                _ => Ok(()),
            });
        })
        .build(app)?;
    app.manage(items);
    state.settings.lock().unwrap().register(app);
    Ok(())
}

#[tauri::command]
pub fn preferences(state: State<Desktop>) -> serde_json::Value {
    let s = state.settings.lock().unwrap();
    serde_json::json!({"settings":*s,"messages":s.messages(),"mac":cfg!(target_os="macos")})
}

#[tauri::command]
pub fn configure(
    app: AppHandle,
    state: State<Desktop>,
    mut settings: Settings,
) -> Result<(), String> {
    if !settings.valid() {
        return Err("settings".into());
    }
    if let Some(store) = &state.store {
        let path = store.lock().unwrap().local.join("settings.json");
        let data = serde_json::to_vec(&settings).map_err(|e| e.to_string())?;
        let mut tmp =
            tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
        use std::io::Write;
        tmp.write_all(&data).map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
    }
    if state.store.is_some() {
        crate::transfer::apply(&app, settings.receive).map_err(|e| e.to_string())?;
    }
    settings.register(&app);
    let messages = settings.messages();
    *state.settings.lock().unwrap() = settings;
    for item in app.state::<Vec<MenuItem<tauri::Wry>>>().iter() {
        item.set_text(&messages[item.id().as_ref()])
            .map_err(|e| e.to_string())?;
    }
    for kind in ["settings", "manager"] {
        if let Some(win) = app.get_webview_window(kind) {
            win.set_title(&messages[kind]).map_err(|e| e.to_string())?;
        }
    }
    app.emit("preferences", ()).map_err(|e| e.to_string())
}
