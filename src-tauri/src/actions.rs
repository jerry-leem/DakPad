use crate::{
    notes::Desktop,
    settings,
    storage::{Filter, Page},
    sync,
};
use serde::Deserialize;
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub async fn open_panel(app: AppHandle, kind: String) -> tauri::Result<()> {
    if matches!(kind.as_str(), "manager" | "settings") {
        settings::panel(&app, &kind)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn search(state: State<'_, Desktop>, filter: Filter) -> Result<Page, String> {
    let notes = state.notes.lock().unwrap();
    let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
    store.search(&notes, filter).map_err(error)
}

#[tauri::command]
pub async fn open_note(
    app: AppHandle,
    state: State<'_, Desktop>,
    id: String,
) -> Result<(), String> {
    let note = {
        let mut notes = state.notes.lock().unwrap();
        let note = notes.get_mut(&id).ok_or("missing")?;
        note.visible = true;
        note.opened = true;
        note.folded = false;
        note.clone()
    };
    if let Some(tile) = app.get_window(&format!("tile-{id}")) {
        tile.destroy().map_err(error)?;
    }
    if let Some(win) = app.get_webview_window(&id) {
        #[cfg(target_os = "linux")]
        if !win.is_resizable().map_err(error)? {
            crate::fold(win.clone(), app.state(), false).map_err(error)?;
            win.emit("storage-change", ()).map_err(error)?;
        }
        win.show().map_err(error)?;
        win.set_focus().map_err(error)?;
    } else {
        crate::open(&app, &id, &note).map_err(error)?;
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct Properties {
    tags: Vec<String>,
    font: Option<String>,
    readonly: bool,
    at: Option<String>,
    repeat: String,
}

#[tauri::command]
pub fn change(
    window: WebviewWindow,
    state: State<Desktop>,
    props: Properties,
) -> Result<(), String> {
    let id = window.label();
    {
        let mut notes = state.notes.lock().unwrap();
        let note = notes.get_mut(id).ok_or("missing")?;
        if note.composing || note.conflict.is_some() {
            return Err("busy".into());
        }
        let locked = note.readonly();
        let doc = note.disk.as_mut().ok_or("missing")?;
        if doc.meta.is_null() {
            return Err("invalid".into());
        }
        if !locked {
            if let Some(at) = props.at {
                if at.parse::<chrono::NaiveDateTime>().is_err()
                    || !matches!(
                        props.repeat.as_str(),
                        "none" | "daily" | "weekly" | "monthly" | "yearly"
                    )
                {
                    return Err("alarm".into());
                }
                if !doc.meta["alarm"].is_mapping() {
                    doc.meta["alarm"] = yaml_serde::Value::Mapping(Default::default());
                }
                doc.meta["alarm"]["at"] = at.into();
                doc.meta["alarm"]["repeat"] = props.repeat.into();
            } else {
                doc.meta.as_mapping_mut().unwrap().remove("alarm");
            }
            doc.meta["tags"] = yaml_serde::to_value(props.tags).map_err(error)?;
            doc.meta["font"] = yaml_serde::to_value(props.font).map_err(error)?;
        }
        doc.meta["readonly"] = props.readonly.into();
        note.dirty = Some(Instant::now());
    }
    sync::wake(&window);
    state.save(Some(id)).map_err(error)?;
    window
        .emit_to("manager", "library-change", ())
        .map_err(error)?;
    window.emit_to(id, "storage-change", ()).map_err(error)
}

#[tauri::command]
pub fn conceal(window: WebviewWindow, state: State<Desktop>, hidden: bool) -> Result<(), String> {
    state
        .notes
        .lock()
        .unwrap()
        .get_mut(window.label())
        .ok_or("missing")?
        .content_hidden = hidden;
    state.save(Some(window.label())).map_err(error)?;
    window
        .emit_to("manager", "library-change", ())
        .map_err(error)
}

#[tauri::command]
pub fn trash(window: WebviewWindow, state: State<Desktop>) -> Result<(), String> {
    let id = window.label();
    {
        let mut notes = state.notes.lock().unwrap();
        let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
        store
            .trash(id, notes.get_mut(id).ok_or("missing")?)
            .map_err(error)?;
        notes.remove(id);
    }
    window
        .emit_to("manager", "library-change", ())
        .map_err(error)?;
    window.destroy().map_err(error)
}

#[tauri::command]
pub async fn from_trash(
    window: WebviewWindow,
    state: State<'_, Desktop>,
    id: String,
    permanent: bool,
) -> Result<(), String> {
    if permanent {
        let m = state.settings.lock().unwrap().messages();
        let answer = rfd::MessageDialog::new()
            .set_title(&m["delete"])
            .set_description(&m["confirm"])
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                m["delete"].clone(),
                m["cancel"].clone(),
            ))
            .show();
        if answer != rfd::MessageDialogResult::Ok
            && answer != rfd::MessageDialogResult::Custom(m["delete"].clone())
        {
            return Ok(());
        }
    }
    {
        let mut notes = state.notes.lock().unwrap();
        let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
        if notes.contains_key(&id) {
            return Err("active".into());
        }
        store.handle_trash(&id, permanent).map_err(error)?;
        if !permanent {
            store.scan(&mut notes).map_err(error)?;
        }
    }
    if !permanent {
        open_note(window.app_handle().clone(), state, id).await?;
    }
    window.emit("library-change", ()).map_err(error)
}

#[tauri::command]
pub async fn import_hmd(app: AppHandle, state: State<'_, Desktop>) -> Result<usize, String> {
    let Some(paths) = rfd::FileDialog::new()
        .add_filter("HMD", &["hmd", "HMD"])
        .pick_files()
    else {
        return Ok(0);
    };
    let mut notes = state.notes.lock().unwrap();
    let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
    let mut imported = 0;
    let mut failures = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let text = (|| -> anyhow::Result<String> {
            let meta = std::fs::metadata(&path)?;
            anyhow::ensure!(meta.len() <= 10 * 1024 * 1024, "HMD file is too large");
            crate::hmd::text(&std::fs::read(&path)?)
        })();
        match text {
            Ok(text) => {
                let id = crate::document::new_id();
                let mut note = crate::notes::Note {
                    text,
                    visible: false,
                    opened: false,
                    ..Default::default()
                };
                if let Err(e) = store.create(&id, &mut note) {
                    failures.push(format!("{name}: {e}"));
                    continue;
                }
                notes.insert(id, note);
                imported += 1;
            }
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    drop(store);
    drop(notes);
    if imported > 0 {
        app.emit_to("manager", "library-change", ())
            .map_err(error)?;
    }
    if failures.is_empty() {
        Ok(imported)
    } else {
        Err(failures.join("; "))
    }
}
