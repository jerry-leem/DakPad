use crate::{
    crypto,
    document::{atomic, new_id},
    notes::Desktop,
};
use age::secrecy::SecretString;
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
    let dir = directory(root, id)?;
    let file = dir.join(name);
    if fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return Ok(file);
    }
    let fallback = if let Some(plain) = name.strip_suffix(".age") {
        dir.join(plain)
    } else {
        dir.join(format!("{name}.age"))
    };
    ensure!(fs::symlink_metadata(&fallback)?.is_file());
    Ok(fallback)
}

pub fn encrypt_all(root: &Path, id: &str, secret: &SecretString) -> Result<()> {
    let dir = directory(root, id)?;
    if !dir.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("age"))
        {
            continue;
        }
        let name = path
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("attachment"))?
            .to_string_lossy();
        let target = dir.join(format!("{name}.age"));
        let ciphertext = crypto::encrypt(secret, &fs::read(&path)?)?;
        atomic(&target, &ciphertext, None)?;
        fs::remove_file(&path)?;
    }
    Ok(())
}

pub fn decrypt_all(root: &Path, id: &str, secret: &SecretString) -> Result<()> {
    let dir = directory(root, id)?;
    if !dir.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file()
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("age"))
        {
            continue;
        }
        let name = path
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("attachment"))?
            .to_string_lossy();
        let plain_name = name
            .strip_suffix(".age")
            .ok_or_else(|| anyhow::anyhow!("attachment"))?;
        let target = dir.join(plain_name);
        let plaintext = crypto::decrypt(secret, &fs::read(&path)?)?;
        atomic(&target, &plaintext, None)?;
        fs::remove_file(&path)?;
    }
    Ok(())
}

fn picture(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    // 암호화 첨부는 미리보기를 위해 메모리에서만 복호화한다.
    ext == "age" || matches!(ext.as_str(), "png" | "jpeg" | "jpg" | "gif" | "webp")
}

fn save(
    root: &Path,
    id: &str,
    name: &str,
    bytes: &[u8],
    secret: Option<&SecretString>,
) -> Result<String> {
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
    // 암호화된 메모의 첨부는 디스크에 쓰기 전에 암호화한다.
    let (saved, data) = match secret {
        Some(secret) => (format!("{safe}.age"), crypto::encrypt(secret, bytes)?),
        None => (safe.clone(), bytes.to_vec()),
    };
    let file = dir.join(format!("{}-{saved}", new_id()));
    atomic(&file, &data, None)?;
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
    let state = window.state::<Desktop>();
    let secret = {
        let notes = state.notes.lock().unwrap();
        let note = notes.get(id).ok_or("readonly".to_string())?;
        if note.readonly() || note.content_hidden {
            return Err("readonly".into());
        }
        if note.encrypted {
            let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
            Some(store.passphrase(id).ok_or("locked-note")?)
        } else {
            None
        }
    };
    save(&root, id, &name, &data, secret.as_ref())
        .map(Some)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn image(window: WebviewWindow, url: String) -> Result<tauri::ipc::Response, String> {
    let file = local(&root(&window)?, window.label(), &url).map_err(|e| e.to_string())?;
    if !picture(&file) {
        return Err("image".into());
    }
    let data = if file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("age"))
    {
        // 암호화 첨부는 메모리에서만 복호화하고 평문 임시 파일을 만들지 않는다.
        let state = window.state::<Desktop>();
        let store = state.store.as_ref().ok_or("benchmark")?.lock().unwrap();
        let secret = store.passphrase(window.label()).ok_or("locked-note")?;
        crypto::decrypt(&secret, &fs::read(file).map_err(|e| e.to_string())?)
            .map_err(|e| crypto::map_error(&e))?
    } else {
        fs::read(file).map_err(|e| e.to_string())?
    };
    Ok(tauri::ipc::Response::new(data))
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
    if file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("age"))
    {
        return Err("locked-note".into());
    }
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
    let link = save(root.path(), &id, "사진 (1).png", b"png", None)?;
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

#[test]
fn encrypted_attachments_stay_ciphertext() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("attachments"))?;
    let id = new_id();
    let secret = SecretString::from("hunter2".to_string());
    let link = save(root.path(), &id, "secret.png", b"png-bytes", Some(&secret))?;
    let url = link.split_once("](").unwrap().1.trim_end_matches(')');
    let file = local(root.path(), &id, url)?;
    assert_eq!(file.extension().unwrap(), "age");
    let raw = fs::read(&file)?;
    assert!(!raw.windows(9).any(|w| w == b"png-bytes"));
    assert_eq!(crypto::decrypt(&secret, &raw)?, b"png-bytes");
    Ok(())
}
