#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod backup;
mod document;
mod geometry;
mod locale;
mod notes;
mod storage;
mod sync;

use notes::{clamp_position, Color, Desktop, Note};
use std::{fs, path::PathBuf, time::Instant};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, PhysicalPosition, RunEvent, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

#[cfg(target_os = "macos")]
fn open_tile(app: &AppHandle, label: &str, note: &Note) -> tauri::Result<()> {
    use std::ffi::c_void;
    let side = geometry::side_at(app, note.position)?;
    unsafe extern "C" {
        fn dak_install_tile(window: *mut c_void, rgb: u32);
    }
    let win = tauri::window::WindowBuilder::new(app, format!("tile-{label}"))
        .title("DakPad")
        .decorations(false)
        .resizable(false)
        .visible(false)
        .inner_size(side, side)
        .always_on_top(note.pinned)
        .build()?;
    let rgb = match note.color {
        Color::Yellow => 0xffdf86,
        Color::Green => 0xabe4be,
        Color::Blue => 0xacd6ff,
        Color::Pink => 0xffbacd,
        Color::Purple => 0xd4bafa,
        Color::Gray => 0xd2d8df,
    };
    // The native handle is borrowed only for this synchronous AppKit call on the main thread.
    unsafe { dak_install_tile(win.ns_window()?, rgb) };
    restore(&win, label, note)?;
    win.show()?;
    win.set_focus()
}

fn restore(win: &tauri::Window, label: &str, note: &Note) -> tauri::Result<()> {
    let state = win.state::<Desktop>();
    if !state.wayland {
        let scale = win.scale_factor()?;
        let size = win.outer_size()?;
        let areas = win
            .available_monitors()?
            .iter()
            .map(|m| {
                let a = m.work_area();
                (
                    a.position.x,
                    a.position.y,
                    a.size.width as i32,
                    a.size.height as i32,
                )
            })
            .collect::<Vec<_>>();
        let i = label
            .trim_start_matches("note-")
            .parse::<i32>()
            .unwrap_or_else(|_| {
                state
                    .notes
                    .lock()
                    .unwrap()
                    .keys()
                    .position(|key| key == label)
                    .unwrap_or(0) as i32
            });
        let offset = (i % 10) * 26;
        let position = note.position.unwrap_or_else(|| {
            let (x, y, _, _) = areas.first().copied().unwrap_or_default();
            let (dx, dy) = if note.folded {
                (650 + i % 5 * 62, 70 + (i / 5 - 2) * 62)
            } else {
                (80 + offset, 80 + offset)
            };
            (
                x + (dx as f64 * scale) as i32,
                y + (dy as f64 * scale) as i32,
            )
        });
        if let Some((x, y)) =
            clamp_position(position, size.width as i32, size.height as i32, &areas)
        {
            win.set_position(PhysicalPosition::new(x, y))?;
        }
    }
    Ok(())
}

fn open(app: &AppHandle, label: &str, note: &Note) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    if note.folded {
        return open_tile(app, label, note);
    }
    let state = app.state::<Desktop>();
    state
        .opening
        .lock()
        .unwrap()
        .insert(label.into(), Instant::now());
    let side = if note.folded {
        geometry::side_at(app, note.position)?
    } else {
        0.
    };
    WebviewWindowBuilder::new(app, label, WebviewUrl::default())
        .title("DakPad")
        .decorations(false)
        .visible(false)
        .inner_size(note.width(side), note.height(side))
        .min_inner_size(
            if note.folded { side } else { 220. },
            if note.folded { side } else { 120. },
        )
        .resizable(!note.folded)
        .always_on_top(!state.wayland && note.pinned)
        .build()?;
    restore(&app.get_window(label).unwrap(), label, note)
}

fn create(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<Desktop>();
    let mut note = Note::default();
    let label = {
        let mut notes = state.notes.lock().unwrap();
        let label = if let Some(store) = &state.store {
            let id = document::new_id();
            store
                .lock()
                .unwrap()
                .create(&id, &mut note)
                .map_err(std::io::Error::other)?;
            id
        } else {
            format!("note-{}", notes.len())
        };
        notes.insert(label.clone(), note.clone());
        label
    };
    if let Err(e) = open(app, &label, &note) {
        state.notes.lock().unwrap().remove(&label);
        return Err(e);
    }
    Ok(())
}

#[tauri::command]
async fn new_note(app: AppHandle) -> tauri::Result<()> {
    create(&app)
}

#[tauri::command]
fn initialize(window: WebviewWindow, state: State<Desktop>) -> serde_json::Value {
    let notes = state.notes.lock().unwrap();
    let note = &notes[window.label()];
    let conflict = note.conflict.as_ref().map(|other| {
        let disk = note.disk.as_ref().unwrap();
        serde_json::json!({"first":disk.text,"second":other.text,"versions":[disk.hash,other.hash]})
    });
    serde_json::json!({"note":note,"messages":state.messages,"wayland":state.wayland,
        "invalid":note.disk.as_ref().is_some_and(|d|d.meta.is_null()),"readonly":note.readonly(),"conflict":conflict})
}

#[tauri::command]
fn color(window: WebviewWindow, state: State<Desktop>, color: Color) {
    if let Some(note) = state.notes.lock().unwrap().get_mut(window.label()) {
        if !note.readonly() {
            note.color = color;
            note.dirty = Some(Instant::now());
        }
    }
    sync::wake(&window);
}

#[tauri::command]
fn ready(window: WebviewWindow) -> tauri::Result<()> {
    window.show()?;
    window.set_focus()
}

#[tauri::command]
fn painted(window: WebviewWindow, state: State<Desktop>) {
    if let Some(start) = state.opening.lock().unwrap().remove(window.label()) {
        eprintln!(
            "{} frame: {:.1} ms",
            window.label(),
            start.elapsed().as_secs_f64() * 1000.
        );
    }
}

#[tauri::command]
fn edit(window: WebviewWindow, state: State<Desktop>, text: String, composing: bool) {
    if let Some(note) = state.notes.lock().unwrap().get_mut(window.label()) {
        if !note.readonly() {
            if note.composing && !composing {
                sync::rescan(&window);
            }
            note.composing = composing;
            if !composing && text != note.text {
                note.text = text;
                note.dirty = Some(Instant::now());
            }
        }
    }
    sync::wake(&window);
}

#[tauri::command]
fn pin(window: WebviewWindow, state: State<Desktop>, pinned: bool) -> tauri::Result<()> {
    if !state.wayland {
        window.set_always_on_top(pinned)?;
        state
            .notes
            .lock()
            .unwrap()
            .get_mut(window.label())
            .unwrap()
            .pinned = pinned;
    }
    Ok(())
}

#[tauri::command]
fn fold(window: WebviewWindow, state: State<Desktop>, folded: bool) -> tauri::Result<()> {
    let pos = window.outer_position().ok();
    let note = {
        let mut notes = state.notes.lock().unwrap();
        let note = notes.get_mut(window.label()).unwrap();
        if !state.wayland {
            note.position = pos.map(|p| (p.x, p.y));
        }
        let mut next = note.clone();
        next.folded = folded;
        next
    };
    #[cfg(target_os = "macos")]
    {
        if !folded {
            return Ok(());
        }
        open_tile(window.app_handle(), window.label(), &note)?;
        state
            .notes
            .lock()
            .unwrap()
            .insert(window.label().into(), note);
        state.save(Some(window.label()))?;
        window.destroy()
    }
    #[cfg(not(target_os = "macos"))]
    {
        use tauri::LogicalSize;
        let side = geometry::side_at(window.app_handle(), note.position)?;
        if !folded {
            window.set_resizable(true)?;
        }
        let min = if folded {
            LogicalSize::new(side, side)
        } else {
            LogicalSize::new(220., 120.)
        };
        window.set_min_size(Some(min))?;
        window.set_size(LogicalSize::new(note.width(side), note.height(side)))?;
        if folded {
            window.set_resizable(false)?;
        }
        restore(
            &window.get_window(window.label()).unwrap(),
            window.label(),
            &note,
        )?;
        state
            .notes
            .lock()
            .unwrap()
            .insert(window.label().into(), note);
        state.save(Some(window.label()))?;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn expand(tile: &tauri::Window, label: &str, state: &Desktop) -> tauri::Result<()> {
    let mut note = state.notes.lock().unwrap()[label].clone();
    let pos = tile.outer_position()?;
    note.position = Some((pos.x, pos.y));
    note.folded = false;
    open(tile.app_handle(), label, &note)?;
    state.notes.lock().unwrap().insert(label.into(), note);
    tile.destroy()?;
    state.save(Some(label))?;
    Ok(())
}

#[tauri::command]
fn drag(window: WebviewWindow) -> tauri::Result<()> {
    window.start_dragging()
}

#[tauri::command]
fn hide(window: WebviewWindow, state: State<Desktop>) -> tauri::Result<()> {
    state
        .notes
        .lock()
        .unwrap()
        .get_mut(window.label())
        .unwrap()
        .visible = false;
    state.save(Some(window.label()))?;
    window.destroy()
}

fn show_all(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<Desktop>();
    let notes = state.notes.lock().unwrap().clone();
    for (label, note) in notes {
        if let Some(win) = app
            .get_window(&label)
            .or_else(|| app.get_window(&format!("tile-{label}")))
        {
            win.show()?;
            win.set_focus()?;
        } else {
            open(app, &label, &note)?;
            state.notes.lock().unwrap().get_mut(&label).unwrap().visible = true;
        }
    }
    Ok(())
}

fn main() {
    let moves = geometry::movement_queue();
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            initialize,
            ready,
            painted,
            new_note,
            edit,
            pin,
            fold,
            drag,
            hide,
            color,
            sync::resolve
        ])
        .setup(|app| {
            let benchmark = std::env::args().any(|a| a == "--benchmark");
            let messages = locale::messages(&sys_locale::get_locale().unwrap_or_default());
            let store = if benchmark {
                None
            } else {
                let local = app.path().app_local_data_dir()?;
                let config = local.join("folder.json");
                let root: PathBuf = if config.try_exists()? {
                    serde_json::from_slice(&fs::read(&config)?)?
                } else if let Some(folder) = rfd::FileDialog::new()
                    .set_title(&messages["folder"])
                    .pick_folder()
                {
                    folder
                } else {
                    app.handle().exit(0);
                    return Ok(());
                };
                let store = storage::Store::open(local, root)?;
                if !config.try_exists()? {
                    document::atomic(&config, &serde_json::to_vec(&store.root)?, None)?;
                }
                Some(store)
            };
            let desktop = Desktop::load(store, messages)?;
            let items = ["new", "show", "quit"]
                .map(|id| MenuItem::with_id(app, id, &desktop.messages[id], true, None::<&str>));
            let [new, show, quit] = items;
            let menu = Menu::with_items(app, &[&new?, &show?, &quit?])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .on_menu_event(|app, event| {
                    let result = match event.id.as_ref() {
                        "new" => create(app),
                        "show" => show_all(app),
                        "quit" => {
                            app.exit(0);
                            Ok(())
                        }
                        _ => Ok(()),
                    };
                    if let Err(e) = result {
                        eprintln!("{e}");
                    }
                })
                .build(app)?;
            let initial = desktop.notes.lock().unwrap().clone();
            app.manage(desktop);
            sync::watch(app.handle())?;
            for (label, note) in initial {
                if note.visible {
                    open(app.handle(), &label, &note)?;
                }
            }
            Ok(())
        })
        .on_window_event(move |window, event| {
            let state = window.state::<Desktop>();
            let label = window
                .label()
                .strip_prefix("tile-")
                .unwrap_or(window.label());
            match event {
                WindowEvent::Moved(pos) if !state.wayland => {
                    if let Some(note) = state.notes.lock().unwrap().get_mut(label) {
                        note.position = Some((pos.x, pos.y));
                    }
                    if window.is_focused().unwrap_or(false) {
                        let _ = moves.send(window.clone());
                    }
                }
                WindowEvent::Resized(size) => {
                    if let Ok(scale) = window.scale_factor() {
                        let size = size.to_logical::<f64>(scale);
                        if let Some(note) = state.notes.lock().unwrap().get_mut(window.label()) {
                            note.resize(size.width, size.height);
                        }
                    }
                }
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    #[cfg(target_os = "macos")]
                    if window.label().starts_with("tile-") {
                        if let Err(e) = expand(window, label, &state) {
                            eprintln!("{e}");
                        }
                        return;
                    }
                    if let Some(win) = window.get_webview_window(window.label()) {
                        if let Err(e) = hide(win, state) {
                            eprintln!("{e}");
                        }
                    }
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("DakPad")
        .run(|app, event| match event {
            RunEvent::ExitRequested { api, code, .. }
                if code.is_none() && app.windows().is_empty() =>
            {
                api.prevent_exit()
            }
            RunEvent::ExitRequested { api, .. } => {
                if let Some(state) = app.try_state::<Desktop>() {
                    if let Err(e) = state.save(None) {
                        api.prevent_exit();
                        sync::report(app, e);
                    }
                }
            }
            _ => {}
        });
}
