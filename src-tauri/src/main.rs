#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod alarm;
mod attachments;
mod backup;
mod bundle;
mod crypto;
mod discover;
mod document;
mod geometry;
mod hmd;
mod locale;
mod net;
mod notes;
mod pair;
mod settings;
mod storage;
mod sync;
#[cfg(target_os = "linux")]
mod tile_linux;
#[cfg(windows)]
mod tile_windows;
mod transfer;
mod update;

use notes::{clamp_position, Color, Desktop, Note};
use std::{fs, path::PathBuf, time::Instant};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, RunEvent, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

// Windows deadlocks if a webview is created inside an event handler.
pub fn defer(app: &AppHandle, f: impl FnOnce(&AppHandle) -> tauri::Result<()> + Send + 'static) {
    let app = app.clone();
    let run = move || {
        if let Err(e) = f(&app) {
            sync::report(&app, e)
        }
    };
    #[cfg(windows)]
    std::thread::spawn(run);
    #[cfg(not(windows))]
    run();
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn open_tile(app: &AppHandle, label: &str, note: &Note) -> tauri::Result<()> {
    let side = geometry::side_at(app, note.position)?;
    let win = tauri::window::WindowBuilder::new(app, format!("tile-{label}"))
        .title(app.config().product_name.as_deref().unwrap_or_default())
        .decorations(false)
        .resizable(false)
        .visible(false)
        .inner_size(side, side)
        .always_on_top(note.pinned);
    // Without a minimum size Windows widens small windows; the shadow adds a border.
    #[cfg(windows)]
    let win = win.min_inner_size(side, side).shadow(false);
    let win = win.build()?;
    let rgb = match note.color {
        Color::Yellow => 0xffdf86,
        Color::Green => 0xabe4be,
        Color::Blue => 0xacd6ff,
        Color::Pink => 0xffbacd,
        Color::Purple => 0xd4bafa,
        Color::Gray => 0xd2d8df,
    };
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn dak_install_tile(window: *mut std::ffi::c_void, rgb: u32);
        }
        // The native handle is borrowed only for this synchronous AppKit call on the main thread.
        unsafe { dak_install_tile(win.ns_window()?, rgb) };
    }
    #[cfg(windows)]
    {
        // A window can only be subclassed from the thread that owns it.
        let hwnd = win.hwnd()?.0 as usize;
        app.run_on_main_thread(move || unsafe { tile_windows::install(hwnd as _, rgb) })?;
    }
    #[cfg(target_os = "linux")]
    {
        // GTK widgets can only be touched from the thread that owns the window.
        let win = win.clone();
        app.run_on_main_thread(move || {
            if let (Ok(gtk_win), Ok(vbox)) = (win.gtk_window(), win.default_vbox()) {
                tile_linux::install(&gtk_win, &vbox, side.round() as i32, rgb);
            }
        })?;
    }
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

// On Linux each webview spawns its own WebKitWebProcess unless it shares one with an
// existing webview. Reusing the WebView of any live window makes the new webview join
// that web process. Falls back to an independent process when no live webview exists.
#[cfg(target_os = "linux")]
fn with_shared_web_process<'a, R: tauri::Runtime, M: Manager<R>>(
    app: &AppHandle<R>,
    builder: WebviewWindowBuilder<'a, R, M>,
) -> WebviewWindowBuilder<'a, R, M> {
    struct SendWebView(Option<webkit2gtk::WebView>);
    // webkit2gtk::WebView is not Send. Only the reference moves here; every WebKit call
    // on it happens on the main thread.
    unsafe impl Send for SendWebView {}
    let (tx, rx) = std::sync::mpsc::channel();
    for win in app.webview_windows().values() {
        let tx = tx.clone();
        if win
            .with_webview(move |pw| {
                let _ = tx.send(SendWebView(Some(pw.inner())));
            })
            .is_ok()
        {
            break;
        }
    }
    drop(tx);
    // On the main thread the callback has already run; other threads wait for it.
    match rx.recv() {
        Ok(SendWebView(Some(view))) => builder.with_related_view(view),
        _ => builder,
    }
}

fn open(app: &AppHandle, label: &str, note: &Note) -> tauri::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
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
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::default())
        .title(app.config().product_name.as_deref().unwrap_or_default())
        .decorations(false)
        .visible(false)
        .inner_size(note.width(side), note.height(side))
        .min_inner_size(
            if note.folded { side } else { 220. },
            if note.folded { side } else { 120. },
        )
        .resizable(!note.folded)
        .always_on_top(!state.wayland && note.pinned);
    #[cfg(target_os = "linux")]
    let builder = with_shared_web_process(app, builder);
    builder.build()?;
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
    app.emit_to("manager", "library-change", ())?;
    Ok(())
}

#[tauri::command]
async fn new_note(app: AppHandle) -> tauri::Result<()> {
    create(&app)
}

#[tauri::command]
fn initialize(window: WebviewWindow, state: State<Desktop>) -> serde_json::Value {
    let notes = state.notes.lock().unwrap();
    let Some(note) = notes.get(window.label()) else {
        return serde_json::Value::Null;
    };
    let meta = note.disk.as_ref().map(|doc| &doc.meta);
    let settings = state.settings.lock().unwrap();
    // An encrypted note never leaks its plaintext, not even through the
    // conflict JSON; the frontend shows the lock screen instead.
    let conflict = if note.encrypted {
        None
    } else {
        note.conflict.as_ref().map(|other| {
            let disk = note.disk.as_ref().unwrap();
            serde_json::json!({"first":disk.text,"second":other.text,"versions":[disk.hash,other.hash]})
        })
    };
    let unlocked = state
        .store
        .as_ref()
        .is_some_and(|s| s.lock().unwrap().passphrase(window.label()).is_some());
    serde_json::json!({"note":note,"messages":settings.messages(),"settings":*settings,
        "tags":meta.map(|m|&m["tags"]),"font":meta.map(|m|&m["font"]),"alarm":meta.map(|m|&m["alarm"]),
        "locked":meta.and_then(|m|m["readonly"].as_bool()).unwrap_or(false),"unlocked":unlocked,"wayland":state.wayland,
        "invalid":note.disk.as_ref().is_some_and(|d|d.meta.is_null()&&!d.encrypted()),
        "readonly":note.readonly(),"conflict":conflict})
}

#[tauri::command]
fn color(window: WebviewWindow, state: State<Desktop>, color: Color) {
    if let Some(note) = state.notes.lock().unwrap().get_mut(window.label()) {
        // Encrypted notes keep their color in the locked front matter; the
        // app cannot change it without rewriting the ciphertext.
        if !note.readonly() && !note.encrypted {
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

#[cfg_attr(windows, tauri::command(async))]
#[cfg_attr(not(windows), tauri::command)]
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
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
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
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
fn expand(tile: &tauri::Window, label: &str, state: &Desktop) -> tauri::Result<()> {
    let mut note = state.notes.lock().unwrap()[label].clone();
    if !state.wayland {
        let pos = tile.outer_position()?;
        note.position = Some((pos.x, pos.y));
    }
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
    let notes: Vec<_> = state
        .notes
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, note)| note.opened)
        .map(|(id, note)| (id.clone(), note.clone()))
        .collect();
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

fn hide_all(app: &AppHandle) -> tauri::Result<()> {
    let state = app.state::<Desktop>();
    let labels: Vec<_> = state
        .notes
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, n)| n.visible)
        .map(|(id, _)| id.clone())
        .collect();
    for label in labels {
        if let Some(win) = app
            .get_window(&label)
            .or_else(|| app.get_window(&format!("tile-{label}")))
        {
            state.notes.lock().unwrap().get_mut(&label).unwrap().visible = false;
            state.save(Some(&label))?;
            win.destroy()?;
        }
    }
    Ok(())
}

fn toggle_all(app: &AppHandle) -> tauri::Result<()> {
    let visible = app
        .state::<Desktop>()
        .notes
        .lock()
        .unwrap()
        .values()
        .any(|n| n.visible);
    if visible {
        hide_all(app)
    } else {
        show_all(app)
    }
}

fn main() {
    // WebKitGTK's DMA-BUF renderer more than doubles memory use. It is turned off before
    // any thread starts, and a value set by the user wins.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    let moves = geometry::movement_queue();
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if app.try_state::<Desktop>().is_some() {
                defer(app, |app| settings::panel(app, "manager"));
            }
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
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
            actions::search,
            actions::open_note,
            actions::change,
            actions::trash,
            actions::from_trash,
            actions::conceal,
            actions::import_hmd,
            actions::encrypt_note,
            actions::unlock_note,
            actions::lock_note,
            actions::decrypt_note,
            transfer::peers,
            transfer::send_note,
            actions::open_panel,
            settings::preferences,
            settings::configure,
            attachments::attach,
            attachments::open_link,
            attachments::image,
            sync::resolve
        ])
        .setup(|app| {
            let benchmark = std::env::args().any(|a| a == "--benchmark");
            let local = app.path().app_local_data_dir()?;
            let settings = settings::Settings::load((!benchmark).then_some(local.as_path()))?;
            let messages = settings.messages();
            let store = if benchmark {
                None
            } else {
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
            let desktop = Desktop::load(store, settings)?;
            let initial: Vec<_> = desktop
                .notes
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, n)| n.visible)
                .map(|(id, n)| (id.clone(), n.clone()))
                .collect();
            let receive = desktop.settings.lock().unwrap().receive;
            app.manage(desktop);
            app.manage(transfer::Network::default());
            settings::setup(app.handle())?;
            if !benchmark && !cfg!(debug_assertions) {
                update::watch(app.handle());
            }
            if receive {
                if let Err(e) = transfer::apply(app.handle(), true) {
                    sync::report(app.handle(), e);
                }
            }
            sync::watch(app.handle())?;
            if initial.is_empty() {
                settings::panel(app.handle(), "manager")?;
            }
            for (label, note) in initial {
                open(app.handle(), &label, &note)?;
            }
            Ok(())
        })
        .on_window_event(move |window, event| {
            if matches!(window.label(), "manager" | "settings") {
                return;
            }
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
                    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
                    if window.label().starts_with("tile-") {
                        let (tile, id) = (window.clone(), label.to_string());
                        defer(window.app_handle(), move |_| {
                            expand(&tile, &id, &tile.state())
                        });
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
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => {
                if let Err(e) = settings::panel(app, "manager") {
                    sync::report(app, e)
                }
            }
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
