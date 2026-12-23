use crate::{
    document::{atomic, new_id},
    notes::Desktop,
};
use anyhow::{ensure, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tauri::{Manager, WebviewWindow};
use tauri_plugin_opener::OpenerExt;

fn directory(root: &Path, id: &str) -> Result<PathBuf> {
    ensure!(id.parse::<ulid::Ulid>().is_ok());
    let base = root.join("attachments");
    let dir = base.join(id);
    ensure!(fs::symlink_metadata(&base)?.is_dir() && !dir.is_symlink());
    Ok(dir)
}

fn local(root: &Path, id: &str, url: &str) -> Result<PathBuf> {
    let name = url
        .strip_prefix(&format!("../attachments/{id}/"))
        .ok_or_else(|| anyhow::anyhow!("attachment"))?;
    ensure!(!name.contains(['/', '\\', ':']) && Path::new(name).file_name().is_some());
    let file = directory(root, id)?.join(name);
    ensure!(fs::symlink_metadata(&file)?.is_file());
    Ok(file)
}

fn picture(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpeg" | "jpg" | "gif" | "webp"
    )
}

fn save(root: &Path, id: &str, name: &str, bytes: &[u8]) -> Result<String> {
    let dir = directory(root, id)?;
    fs::create_dir_all(&dir)?;
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let file = dir.join(format!("{}-{safe}", new_id()));
    atomic(&file, bytes, None)?;
    let prefix = if picture(&file) { "!" } else { "" };
    Ok(format!(
        "{prefix}[{safe}](../attachments/{id}/{})",
        file.file_name().unwrap().to_string_lossy()
    ))
}

fn root(window: &WebviewWindow) -> Result<PathBuf, String> {
    let state = window.state::<Desktop>();
    let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
    Ok(store.root.clone())
}

#[tauri::command]
pub async fn attach(
    window: WebviewWindow,
    paste: Option<Vec<u8>>,
) -> Result<Option<String>, String> {
    let id = window.label();
    let root = root(&window)?;
    let (name, data) = if let Some(bytes) = paste {
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("png".into());
        }
        ("image.png".to_string(), bytes)
    } else {
        let Some(file) = rfd::FileDialog::new().pick_file() else {
            return Ok(None);
        };
        (
            file.file_name()
                .ok_or("file")?
                .to_string_lossy()
                .to_string(),
            fs::read(file).map_err(|e| e.to_string())?,
        )
    };
    if window
        .state::<Desktop>()
        .notes
        .lock()
        .unwrap()
        .get(id)
        .is_none_or(|n| n.readonly() || n.content_hidden)
    {
        return Err("readonly".into());
    }
    save(&root, id, &name, &data)
        .map(Some)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn image(window: WebviewWindow, url: String) -> Result<tauri::ipc::Response, String> {
    let file = local(&root(&window)?, window.label(), &url).map_err(|e| e.to_string())?;
    if !picture(&file) {
        return Err("image".into());
    }
    Ok(tauri::ipc::Response::new(
        fs::read(file).map_err(|e| e.to_string())?,
    ))
}

#[tauri::command]
pub fn open_link(window: WebviewWindow, url: String) -> Result<(), String> {
    if let Ok(parsed) = tauri::Url::parse(&url) {
        if matches!(parsed.scheme(), "https" | "http") && parsed.host().is_some() {
            return window
                .opener()
                .open_url(parsed.as_str(), None::<&str>)
                .map_err(|e| e.to_string());
        }
        return Err("scheme".into());
    }
    let file = local(&root(&window)?, window.label(), &url).map_err(|e| e.to_string())?;
    window
        .opener()
        .reveal_item_in_dir(file)
        .map_err(|e| e.to_string())
}

#[test]
fn links_stay_with_their_note() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("attachments"))?;
    let id = new_id();
    let link = save(root.path(), &id, "사진 (1).png", b"png")?;
    assert!(link.starts_with("![사진__1_.png]"));
    let url = link.split_once("](").unwrap().1.trim_end_matches(')');
    assert_eq!(fs::read(local(root.path(), &id, url)?)?, b"png");
    assert!(local(root.path(), &new_id(), url).is_err());
    assert!(local(
        root.path(),
        &id,
        &format!("../attachments/{id}/../../notes/a.md")
    )
    .is_err());
    assert!(local(root.path(), &id, "https://example.org/a.png").is_err());
    Ok(())
}
