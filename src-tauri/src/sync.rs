use crate::{backup, notes::Desktop, storage::Choice};
use anyhow::Result;
use notify::{RecursiveMode, Watcher};
use std::{
    sync::mpsc::{channel, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

enum Signal {
    Edit,
    Scan,
}

pub fn wake(win: &WebviewWindow) {
    if let Some(sender) = win.try_state::<Sender<Signal>>() {
        let _ = sender.send(Signal::Edit);
    }
}

pub fn rescan(win: &WebviewWindow) {
    scan_now(win.app_handle());
}

pub fn scan_now(app: &AppHandle) {
    if let Some(sender) = app.try_state::<Sender<Signal>>() {
        let _ = sender.send(Signal::Scan);
    }
}

pub fn report(app: &AppHandle, error: impl std::fmt::Display) {
    eprintln!("{error}");
    let _ = app.emit("storage-error", ());
}

#[tauri::command]
pub fn resolve(
    window: WebviewWindow,
    state: State<Desktop>,
    choice: Choice,
    versions: [String; 2],
) -> Result<(), String> {
    let result = {
        let notes = state.notes.lock().unwrap();
        let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
        store.resolve(&notes[window.label()], choice, &versions)
    };
    rescan(&window);
    result.map_err(|e| e.to_string())
}

fn refresh(app: &AppHandle, ids: Vec<String>) -> tauri::Result<()> {
    for id in ids {
        let note = app
            .state::<Desktop>()
            .notes
            .lock()
            .unwrap()
            .get(&id)
            .cloned();
        if let Some(tile) = app.get_window(&format!("tile-{id}")) {
            tile.destroy()?;
        }
        if let Some(win) = app.get_webview_window(&id) {
            if note.is_some() {
                win.emit_to(&id, "storage-change", ())?;
            } else {
                win.destroy()?;
            }
        } else if let Some(note) = note.filter(|n| n.visible) {
            crate::open(app, &id, &note)?;
        }
    }
    Ok(())
}

fn process(app: &AppHandle, scan: bool) -> Result<Option<Instant>> {
    let state = app.state::<Desktop>();
    let mut notes = state.notes.lock().unwrap();
    let store = state.store.as_ref().unwrap().lock().unwrap();
    let mut changed = Vec::new();
    let mut indexed = false;
    let mut deadline = None;
    for (id, note) in notes.iter_mut() {
        if let Some(at) = note.dirty.filter(|_| !note.composing) {
            let due = at + Duration::from_millis(500);
            if due <= Instant::now() {
                store.flush(id, note)?;
                indexed = true;
                if note.conflict.is_some() {
                    changed.push(id.clone());
                }
            } else {
                deadline = Some(due.min(deadline.unwrap_or(due)));
            }
        }
    }
    if scan {
        changed.extend(store.scan(&mut notes)?);
    }
    drop(store);
    drop(notes);
    if indexed || scan || !changed.is_empty() {
        app.emit_to("manager", "library-change", ())?;
    }
    if !changed.is_empty() {
        changed.sort();
        changed.dedup();
        let handle = app.clone();
        app.run_on_main_thread(move || {
            if let Err(err) = refresh(&handle, changed) {
                report(&handle, err);
            }
        })?;
    }
    Ok(deadline)
}

pub fn watch(app: &AppHandle) -> Result<()> {
    let state = app.state::<Desktop>();
    let Some(store) = &state.store else {
        return Ok(());
    };
    let (root, local) = {
        let store = store.lock().unwrap();
        (store.root.clone(), store.local.clone())
    };
    let (tx, rx) = channel();
    app.manage(tx.clone());
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        if result.is_err()
            || result.is_ok_and(|e| {
                !e.kind.is_access()
                    && (e.need_rescan()
                        || e.paths
                            .iter()
                            .any(|p| p.extension().is_some_and(|ext| ext == "md" || ext == "age")))
            })
        {
            let _ = tx.send(Signal::Scan);
        }
    })?;
    watcher.watch(&root.join("notes"), RecursiveMode::NonRecursive)?;
    watcher.watch(&root.join("trash"), RecursiveMode::NonRecursive)?;
    let handle = app.clone();
    std::thread::spawn(move || {
        let _watcher = watcher;
        let mut save: Option<Instant> = None;
        let mut scan = Some(Instant::now());
        loop {
            let next = save.into_iter().chain(scan).min();
            let received = match next {
                Some(due) if due <= Instant::now() => Err(RecvTimeoutError::Timeout),
                Some(due) => rx.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(Signal::Scan) => {
                    scan.get_or_insert_with(|| Instant::now() + Duration::from_millis(120));
                    continue;
                }
                Ok(Signal::Edit) => {}
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let rescan = scan.is_some_and(|d| d <= Instant::now());
            if rescan {
                scan = None;
            }
            match process(&handle, rescan) {
                Ok(due) => save = due,
                Err(e) => {
                    report(&handle, e);
                    save = None;
                    scan = Some(Instant::now() + Duration::from_secs(3));
                }
            }
        }
    });
    let alarms = app.clone();
    std::thread::spawn(move || loop {
        match ring(&alarms) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => report(&alarms, e),
        }
        std::thread::park_timeout(Duration::from_secs(5));
    });
    let handle = app.clone();
    std::thread::spawn(move || loop {
        if let Err(e) = backup::daily(&root, &local) {
            report(&handle, e);
        }
        std::thread::park_timeout(Duration::from_secs(60));
    });
    Ok(())
}

fn ring(app: &AppHandle) -> Result<bool> {
    let state = app.state::<Desktop>();
    let store = state.store.as_ref().unwrap();
    let due = {
        let notes = state.notes.lock().unwrap();
        store
            .lock()
            .unwrap()
            .due(&notes, chrono::Local::now().naive_local())?
    };
    let Some((id, stamp, title)) = due else {
        return Ok(false);
    };
    let m = state.settings.lock().unwrap().messages();
    let description = if title.is_empty() {
        &m["alarm"]
    } else {
        &title
    };
    // Closing the dialog also counts as seen; otherwise it reappears every few seconds.
    rfd::MessageDialog::new()
        .set_title(&m["alarm"])
        .set_description(description)
        .set_buttons(rfd::MessageButtons::OkCustom(m["ack"].clone()))
        .show();
    store.lock().unwrap().acknowledge(&id, &stamp)?;
    Ok(true)
}
