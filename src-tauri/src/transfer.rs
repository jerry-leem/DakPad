//! 같은 네트워크의 다른 PC로 메모 사본을 보내고 받는다 (명세 10절).

use crate::{bundle, discover, document, net, notes::Desktop, sync};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

/// 주소를 직접 입력할 때 포트를 생략할 수 있게 고정한다. 사용 중이면 다른 포트를 쓴다.
const PORT: u16 = 47654;
/// 첨부 링크에서 메모 ID 자리를 대신하는 표시. 받는 쪽이 새 ID로 바꾼다.
const PLACEHOLDER: &str = "../attachments/{note}/";

/// 받기를 켠 동안에만 값이 있다.
#[derive(Default)]
pub struct Network(Mutex<Option<Receiver>>);

struct Receiver {
    stop: Arc<AtomicBool>,
    _advertisement: Option<discover::Advertisement>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn folders(app: &AppHandle) -> Result<(PathBuf, PathBuf)> {
    let state = app.state::<Desktop>();
    let store = state.store.as_ref().context("benchmark")?.lock().unwrap();
    Ok((store.local.clone(), store.root.clone()))
}

fn identity(local: &Path) -> Result<net::Identity> {
    let (cert, key) = (local.join("peer.cert"), local.join("peer.key"));
    if cert.try_exists()? && key.try_exists()? {
        return Ok(net::Identity {
            cert: fs::read(cert)?,
            key: fs::read(key)?,
        });
    }
    let me = net::generate()?;
    // NamedTempFile은 소유자만 읽을 수 있게 만들어진다.
    for (path, data) in [(key, &me.key), (cert, &me.cert)] {
        let mut file = tempfile::NamedTempFile::new_in(local)?;
        std::io::Write::write_all(&mut file, data)?;
        file.persist(path)?;
    }
    Ok(me)
}

fn trusted(local: &Path) -> Result<Vec<Vec<u8>>> {
    let path = local.join("peers.json");
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn remember(local: &Path, peer: Vec<u8>) -> Result<()> {
    let mut peers = trusted(local)?;
    if !peers.contains(&peer) {
        peers.push(peer);
        let mut file = tempfile::NamedTempFile::new_in(local)?;
        std::io::Write::write_all(&mut file, &serde_json::to_vec(&peers)?)?;
        file.persist(local.join("peers.json"))?;
    }
    Ok(())
}

fn ask(app: &AppHandle, question: &str, detail: &str) -> bool {
    let m = app.state::<Desktop>().settings.lock().unwrap().messages();
    let answer = rfd::MessageDialog::new()
        .set_title(&m[question])
        .set_description(format!("{}\n\n{detail}", m[question]))
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            m["approve"].clone(),
            m["cancel"].clone(),
        ))
        .show();
    answer == rfd::MessageDialogResult::Ok
        || answer == rfd::MessageDialogResult::Custom(m["approve"].clone())
}

fn device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .or_else(|| {
            let out = std::process::Command::new("hostname").output().ok()?;
            Some(String::from_utf8_lossy(&out.stdout).into_owned())
        })
        .map(|name| name.trim().trim_end_matches(".local").to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "DakPad".into())
}

/// 설정에 맞춰 받기를 켜거나 끈다. 꺼져 있으면 포트를 열지 않는다.
pub fn apply(app: &AppHandle, receive: bool) -> Result<()> {
    let network = app.state::<Network>();
    let mut current = network.0.lock().unwrap();
    if !receive {
        *current = None;
        return Ok(());
    }
    if current.is_some() {
        return Ok(());
    }
    let (local, _) = folders(app)?;
    let me = identity(&local)?;
    let listener =
        TcpListener::bind(("0.0.0.0", PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
    listener.set_nonblocking(true)?;
    // 탐색 등록에 실패해도 주소를 직접 입력해 보낼 수 있다.
    let advertisement = discover::advertise(&device_name(), listener.local_addr()?.port())
        .map_err(|e| sync::report(app, e))
        .ok();
    let stop = Arc::new(AtomicBool::new(false));
    let (app, stopped) = (app.clone(), stop.clone());
    std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Err(e) = handle(&app, &local, &me, stream) {
                        sync::report(&app, e);
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    });
    *current = Some(Receiver {
        stop,
        _advertisement: advertisement,
    });
    Ok(())
}

fn handle(app: &AppHandle, local: &Path, me: &net::Identity, stream: TcpStream) -> Result<()> {
    stream.set_nonblocking(false)?;
    let (peer, payload) = net::receive(
        stream,
        me,
        &trusted(local)?,
        &mut |code| ask(app, "pair-question", code),
        &mut |size| {
            ask(
                app,
                "receive-question",
                &format!("{} KB", size.div_ceil(1024)),
            )
        },
    )?;
    remember(local, peer)?;
    import(app, bundle::unpack(&payload)?)
}

fn import(app: &AppHandle, received: bundle::Bundle) -> Result<()> {
    let (_, root) = folders(app)?;
    let id = document::new_id();
    let mut note = crate::notes::Note {
        text: received
            .note
            .replace(PLACEHOLDER, &format!("../attachments/{id}/")),
        ..Default::default()
    };
    save_files(&root, &id, &received.files, || {
        let state = app.state::<Desktop>();
        let mut notes = state.notes.lock().unwrap();
        let store = state.store.as_ref().context("benchmark")?.lock().unwrap();
        store.create(&id, &mut note)?;
        notes.insert(id.clone(), note.clone());
        Ok(())
    })?;
    // 메모는 이미 저장됐으므로 화면 갱신 실패를 수신 실패로 알리지 않는다.
    if let Err(e) = app.emit_to("manager", "library-change", ()) {
        sync::report(app, e);
    }
    crate::defer(app, move |app| crate::open(app, &id, &note));
    Ok(())
}

/// 첨부를 먼저 쓰고 `create`로 메모를 만든다. 어느 쪽이든 실패하면 첨부 폴더를 지운다.
fn save_files(
    root: &Path,
    id: &str,
    files: &[(String, Vec<u8>)],
    create: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if files.is_empty() {
        return create();
    }
    let base = root.join("attachments");
    ensure!(fs::symlink_metadata(&base)?.is_dir(), "attachments");
    let dir = base.join(id);
    fs::create_dir(&dir)?;
    let saved = files
        .iter()
        .try_for_each(|(name, data)| document::atomic(&dir.join(name), data, None).map(drop))
        .and_then(|()| create());
    if saved.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    saved
}

#[derive(serde::Serialize)]
pub struct Found {
    name: String,
    addr: String,
}

#[tauri::command]
pub async fn peers() -> Result<Vec<Found>, String> {
    tauri::async_runtime::spawn_blocking(|| discover::browse(Duration::from_secs(2)))
        .await
        .map_err(|e| e.to_string())?
        .map(|peers| {
            peers
                .into_iter()
                .map(|p| Found {
                    name: p.name,
                    addr: p.addr.to_string(),
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// "주소" 또는 "주소:포트"
fn resolve(addr: &str) -> Result<SocketAddr> {
    let addr = addr.trim();
    addr.to_socket_addrs()
        .or_else(|_| (addr, PORT).to_socket_addrs())?
        .next()
        .context("address")
}

fn pack(root: &Path, id: &str, text: &str) -> Result<Vec<u8>> {
    let mut files = Vec::new();
    let dir = root.join("attachments").join(id);
    if dir.try_exists()? {
        ensure!(!dir.is_symlink(), "attachments");
        let mut total = 0;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            total += entry.metadata()?.len();
            ensure!(total <= bundle::MAX_BYTES as u64, "too large");
            files.push((
                entry.file_name().to_string_lossy().into_owned(),
                fs::read(entry.path())?,
            ));
        }
    }
    bundle::pack(&bundle::Bundle {
        note: text.replace(&format!("../attachments/{id}/"), PLACEHOLDER),
        files,
    })
}

#[tauri::command]
pub async fn send_note(
    window: WebviewWindow,
    state: State<'_, Desktop>,
    addr: String,
) -> Result<(), String> {
    let app = window.app_handle().clone();
    let id = window.label().to_owned();
    let (encrypted, text) = {
        let notes = state.notes.lock().unwrap();
        let note = notes.get(&id).ok_or("missing")?;
        (note.encrypted, note.text.clone())
    };
    // 전송은 평문을 네트워크로 보내므로 암호화된 메모는 보낼 수 없다.
    if encrypted {
        return Err("encrypted-note".to_string());
    }
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        let (local, root) = folders(&app)?;
        let payload = pack(&root, &id, &text)?;
        let stream = TcpStream::connect_timeout(&resolve(&addr)?, Duration::from_secs(10))?;
        let peer = net::send(
            stream,
            &identity(&local)?,
            &trusted(&local)?,
            &mut |code| ask(&app, "pair-question", code),
            &payload,
        )?;
        remember(&local, peer)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_port_is_optional() {
        assert_eq!(resolve(" 127.0.0.1 ").unwrap().port(), PORT);
        assert_eq!(resolve("127.0.0.1:9").unwrap().port(), 9);
    }

    #[test]
    fn attachment_links_move_to_the_received_note() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("attachments").join("A");
        fs::create_dir_all(&files).unwrap();
        fs::write(files.join("a.txt"), b"a").unwrap();
        let payload = pack(dir.path(), "A", "[a](../attachments/A/a.txt)").unwrap();
        let received = bundle::unpack(&payload).unwrap();
        assert_eq!(received.note, "[a](../attachments/{note}/a.txt)");
        assert_eq!(received.files, [("a.txt".to_owned(), b"a".to_vec())]);
    }

    #[test]
    fn failed_receive_leaves_no_attachments() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("attachments")).unwrap();
        let files = [("a.txt".to_owned(), b"a".to_vec())];
        let result = save_files(dir.path(), "A", &files, || anyhow::bail!("full"));
        assert!(result.is_err());
        assert!(!dir.path().join("attachments/A").exists());
    }

    #[test]
    fn peers_are_remembered_once() {
        let dir = tempfile::tempdir().unwrap();
        remember(dir.path(), vec![1]).unwrap();
        remember(dir.path(), vec![1]).unwrap();
        assert_eq!(trusted(dir.path()).unwrap(), [vec![1]]);
        let me = identity(dir.path()).unwrap();
        assert_eq!(identity(dir.path()).unwrap().cert, me.cert);
    }
}
