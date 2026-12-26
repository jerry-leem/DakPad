use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};
use tempfile::{tempdir, TempDir};

fn setup() -> Result<(TempDir, Store, Notes, String)> {
    let base = tempdir()?;
    let root = base.path().join("DakPad");
    fs::create_dir(&root)?;
    let mut store = Store::open(base.path().join("local"), root)?;
    let mut notes = Notes::new();
    store.start(&mut notes)?;
    let id = notes.keys().next().unwrap().clone();
    Ok((base, store, notes, id))
}

fn edit(note: &mut Note, text: &str) {
    note.text = text.into();
    note.dirty = Some(Instant::now());
}

pub fn before_replace(path: &Path) {
    if std::env::var_os("DAKPAD_CRASH_FILE").as_deref() == Some(path.as_os_str()) {
        println!("ready");
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

#[test]
fn forced_termination_during_100_saves() -> Result<()> {
    if let Some(path) = std::env::var_os("DAKPAD_CRASH_FILE") {
        let mut doc = Document::read(path.into())?;
        doc.text = "새 데이터".repeat(2000);
        doc.write()?;
        return Ok(());
    }
    let (_base, store, mut notes, id) = setup()?;
    let note = notes.get_mut(&id).unwrap();
    let path = note.disk.as_ref().unwrap().path.clone();
    for i in 0..100 {
        edit(note, &format!("기록 {i}"));
        store.flush(&id, note)?;
        let saved = fs::read(&path)?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "storage::tests::forced_termination_during_100_saves",
                "--nocapture",
            ])
            .env("DAKPAD_CRASH_FILE", &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        assert!(lines.any(|l| l.unwrap() == "ready"));
        child.kill()?;
        assert!(!child.wait()?.success());
        assert_eq!(fs::read(&path)?, saved);
        assert_eq!(Document::read(path.clone())?.text, note.text);
    }
    Ok(())
}

#[test]
fn yaml_newlines_and_rebuild() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let path = notes[&id].disk.as_ref().unwrap().path.clone();
    fs::write(&path,format!("---\r\nid: {id}\r\ncreated: 2026-12-24T00:00:00+09:00\r\ncolor: violet\r\nextra:\r\n  nested: [3, 4]\r\ntags: [회의]\r\n---\r\n원문"))?;
    assert_eq!(store.scan(&mut notes)?, [id.as_str()]);
    let note = notes.get_mut(&id).unwrap();
    assert_eq!(note.color, crate::notes::Color::Yellow);
    edit(note, "한글\n내용");
    store.flush(&id, note)?;
    let raw = fs::read_to_string(&path)?;
    assert!(!raw.replace("\r\n", "").contains('\n'));
    assert!(raw.ends_with("한글\r\n내용"));
    let restored = Document::read(path)?;
    assert_eq!(restored.meta["extra"]["nested"][1], 4);
    assert_eq!(restored.meta["color"], "violet");
    let (local, root) = (store.local.clone(), store.root.clone());
    drop(store);
    fs::remove_file(local.join("dakpad.sqlite3"))?;
    let mut reopened = Store::open(local, root)?;
    reopened.start(&mut Notes::new())?;
    let rows:i64=reopened.db.query_row("SELECT count(*) FROM note_index JOIN note_fts USING(note_id) WHERE note_id=? AND body=? AND tags=?",params![id,"한글\n내용","회의"],|row|row.get(0))?;
    assert_eq!(rows, 1);
    Ok(())
}

#[test]
fn malformed_is_untouched_and_plain_markdown_gets_id() -> Result<()> {
    let (_base, store, mut notes, _) = setup()?;
    let invalid = store.root.join("notes/bad.md");
    let raw = "---\ntags: [\n---\n안녕";
    fs::write(&invalid, raw)?;
    fs::write(store.root.join("notes/plain.md"), "제목\n본문")?;
    store.scan(&mut notes)?;
    let bad = notes.values().find(|n| n.text == raw).unwrap();
    assert!(bad.readonly());
    assert_eq!(fs::read_to_string(invalid)?, raw);
    let imported = notes
        .values()
        .find(|n| n.text == "제목\n본문")
        .unwrap()
        .disk
        .as_ref()
        .unwrap();
    assert!(imported.id.parse::<ulid::Ulid>().is_ok());
    assert_eq!(imported.path.file_stem().unwrap(), imported.id.as_str());
    assert!(store.scan(&mut notes)?.is_empty());
    Ok(())
}

#[test]
fn two_clients_keep_both_across_restart_with_attachments() -> Result<()> {
    let (base, store, mut a, id) = setup()?;
    let mut b = Notes::new();
    let mut other = Store::open(base.path().join("client-b"), store.root.clone())?;
    other.start(&mut b)?;
    let dir = store.root.join("attachments").join(&id);
    fs::create_dir(&dir)?;
    fs::write(dir.join("test.png"), b"data")?;
    let link = format!("![x](../attachments/{id}/test.png)");
    edit(a.get_mut(&id).unwrap(), &format!("A\n{link}"));
    edit(b.get_mut(&id).unwrap(), &format!("B\n{link}"));
    store.flush(&id, a.get_mut(&id).unwrap())?;
    other.flush(&id, b.get_mut(&id).unwrap())?;
    assert!(b[&id].conflict.is_some());
    drop(other);
    let mut reopened = Store::open(base.path().join("client-b"), store.root.clone())?;
    let mut notes = Notes::new();
    reopened.start(&mut notes)?;
    let note = &notes[&id];
    let second = note.conflict.as_ref().unwrap();
    let hashes = [
        note.disk.as_ref().unwrap().hash.clone(),
        second.hash.clone(),
    ];
    assert!(reopened
        .resolve(note, Choice::First, &[String::new(), String::new()])
        .is_err());
    reopened.resolve(note, Choice::Both, &hashes)?;
    reopened.scan(&mut notes)?;
    assert_eq!(notes.len(), 2);
    assert!(notes[&id].text.starts_with('A'));
    for (key, note) in &notes {
        if key != &id {
            assert!(note.text.starts_with('B'));
        }
        assert!(note.text.contains(&format!("attachments/{key}/test.png")));
        assert_eq!(
            fs::read(store.root.join("attachments").join(key).join("test.png"))?,
            b"data"
        );
        assert!(note.conflict.is_none());
    }
    Ok(())
}

#[test]
fn offline_edits_survive_conflict_copy_and_return_sync() -> Result<()> {
    let (base, a, mut left, id) = setup()?;
    let peer = base.path().join("peer");
    fs::create_dir(&peer)?;
    let mut b = Store::open(base.path().join("peer-local"), peer)?;
    let file = format!("notes/{id}.md");
    fs::copy(a.root.join(&file), b.root.join(&file))?;
    let mut right = Notes::new();
    b.start(&mut right)?;

    for (store, notes, label) in [(&a, &mut left, "서울"), (&b, &mut right, "부산")] {
        let dir = store.root.join("attachments").join(&id);
        fs::create_dir(&dir)?;
        fs::write(dir.join(format!("{label}.txt")), label)?;
        let note = notes.get_mut(&id).unwrap();
        edit(
            note,
            &format!("{label}\n[파일](../attachments/{id}/{label}.txt)"),
        );
        store.flush(&id, note)?;
        assert!(note.conflict.is_none());
    }

    // Simulate the sync provider delivering the second revision as a sibling file.
    let sibling = "notes/other.md";
    let attachment = format!("attachments/{id}/부산.txt");
    fs::copy(b.root.join(&attachment), a.root.join(&attachment))?;
    fs::copy(b.root.join(&file), a.root.join(sibling))?;
    fs::rename(b.root.join(&file), b.root.join(sibling))?;
    fs::copy(a.root.join(&file), b.root.join(&file))?;
    a.scan(&mut left)?;
    b.scan(&mut right)?;
    assert!(right[&id].conflict.is_some());
    let note = &left[&id];
    let versions = [
        note.disk.as_ref().unwrap().hash.clone(),
        note.conflict.as_ref().unwrap().hash.clone(),
    ];
    a.resolve(note, Choice::Both, &versions)?;
    a.scan(&mut left)?;
    assert!(!a.root.join(sibling).exists());
    fs::remove_file(b.root.join(sibling))?;
    for key in left.keys() {
        let path = format!("notes/{key}.md");
        fs::copy(a.root.join(&path), b.root.join(&path))?;
        let dir = format!("attachments/{key}");
        fs::create_dir_all(b.root.join(&dir))?;
        for entry in fs::read_dir(a.root.join(&dir))? {
            let entry = entry?;
            fs::copy(entry.path(), b.root.join(&dir).join(entry.file_name()))?;
        }
    }
    for store in [a, b] {
        let mut notes = Notes::new();
        let (local, root) = (store.local.clone(), store.root.clone());
        drop(store);
        Store::open(local, root.clone())?.start(&mut notes)?;
        assert_eq!(notes.len(), 2);
        assert!(notes.contains_key(&id));
        for (key, note) in notes {
            let label = if key == id { "서울" } else { "부산" };
            let link = format!("../attachments/{key}/{label}.txt");
            assert_eq!(note.text, format!("{label}\n[파일]({link})"));
            assert_eq!(fs::read_to_string(root.join("notes").join(link))?, label);
            assert!(note.conflict.is_none());
        }
    }
    Ok(())
}

#[test]
fn duplicate_id_by_content_and_external_changes() -> Result<()> {
    for choice in [Choice::First, Choice::Second] {
        let (_base, store, mut notes, id) = setup()?;
        let mut doc = notes[&id].disk.clone().unwrap();
        doc.text = "외부".into();
        doc.write()?;
        store.scan(&mut notes)?;
        assert_eq!(notes[&id].text, "외부");
        doc.path = doc.path.with_file_name("different-name.md");
        doc.hash.clear();
        doc.text = "사본".into();
        doc.write()?;
        store.scan(&mut notes)?;
        let note = &notes[&id];
        let versions = [
            note.disk.as_ref().unwrap().hash.clone(),
            note.conflict.as_ref().unwrap().hash.clone(),
        ];
        let expected = if matches!(choice, Choice::First) {
            "외부"
        } else {
            "사본"
        };
        store.resolve(note, choice, &versions)?;
        store.scan(&mut notes)?;
        assert_eq!(notes[&id].text, expected);
        assert!(notes[&id].conflict.is_none());
    }
    Ok(())
}

#[test]
fn watcher_defers_during_composition_and_keeps_dirty_text() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let note = notes.get_mut(&id).unwrap();
    let mut remote = note.disk.clone().unwrap();
    edit(note, "편집 중");
    note.composing = true;
    remote.text = "외부 변경".into();
    remote.write()?;
    assert!(store.scan(&mut notes)?.is_empty());
    assert_eq!(notes[&id].text, "편집 중");
    notes.get_mut(&id).unwrap().composing = false;
    assert!(store.scan(&mut notes)?.contains(&id));
    assert_eq!(notes[&id].conflict.as_ref().unwrap().text, "외부 변경");
    assert_eq!(notes[&id].disk.as_ref().unwrap().text, "편집 중");
    assert!(store.scan(&mut notes)?.is_empty());
    Ok(())
}

#[test]
fn prototype_import_once_and_restore_window() -> Result<()> {
    let base = tempdir()?;
    let root = base.path().join("vault");
    fs::create_dir(&root)?;
    let mut store = Store::open(base.path().join("local"), root)?;
    let legacy = store.local.join("prototype.json");
    let old = Note {
        text: "이전 본문".into(),
        folded: true,
        pinned: true,
        position: Some((12, 34)),
        ..Note::default()
    };
    let data = serde_json::to_vec(&BTreeMap::from([("note-0", old)]))?;
    fs::write(&legacy, &data)?;
    for _ in 0..2 {
        let mut notes = Notes::new();
        store.start(&mut notes)?;
        assert_eq!(notes.len(), 1);
        let note = notes.values().next().unwrap();
        assert_eq!(note.text, "이전 본문");
        assert!(note.folded && note.pinned);
        assert_eq!(note.position, Some((12, 34)));
        assert_eq!(fs::read(&legacy)?, data);
    }
    Ok(())
}

#[test]
fn normalized_search_tags_and_hidden_titles() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let note = notes.get_mut(&id).unwrap();
    edit(note, "한글검색\n회의록과 \"인용\"");
    note.disk.as_mut().unwrap().meta["tags"] = yaml_serde::to_value(["업무", "정기모임"])?;
    store.flush(&id, note)?;
    let search = |q: &str, notes: &Notes| -> Result<serde_json::Value> {
        let filter = serde_json::from_value(serde_json::json!({"query":q}))?;
        Ok(serde_json::to_value(store.search(notes, filter)?)?)
    };
    for query in [
        "회",
        "회의",
        "회의록",
        "한글검색",
        "한글검색",
        "업무",
        "정기모임",
        "\"인용\"",
    ] {
        let page = search(query, &notes)?;
        assert_eq!(page["total"], 1, "{query}");
        assert_eq!(page["entries"][0]["title"], "한글검색");
    }
    assert_eq!(search("%_", &notes)?["total"], 0);
    let note = notes.get_mut(&id).unwrap();
    note.content_hidden = true;
    store.flush(&id, note)?;
    assert!(store.restore(&id)?.content_hidden);
    assert_eq!(search("한글", &notes)?["entries"][0]["title"], "");
    assert!(notes[&id].text.starts_with("한"));
    Ok(())
}

#[test]
fn past_alarm_is_acknowledged_once_per_pc_and_occurrence() -> Result<()> {
    let (base, store, mut notes, id) = setup()?;
    let note = notes.get_mut(&id).unwrap();
    edit(note, "회의");
    note.disk.as_mut().unwrap().meta["alarm"] =
        yaml_serde::from_str("at: 2026-01-31T09:00:00\nrepeat: monthly")?;
    store.flush(&id, note)?;
    let now = "2026-03-01T10:00:00".parse()?;
    let (_, stamp, title) = store.due(&notes, now)?.unwrap();
    assert_eq!(stamp, "2026-02-28 09:00:00");
    assert_eq!(title, "회의");
    store.acknowledge(&id, &stamp)?;
    let (local, root) = (store.local.clone(), store.root.clone());
    drop(store);
    let mut reopened = Store::open(local, root.clone())?;
    let mut restored = Notes::new();
    reopened.start(&mut restored)?;
    assert!(reopened.due(&restored, now)?.is_none());
    assert!(reopened
        .due(&restored, "2026-03-31T09:00:00".parse()?)?
        .is_some());
    let other = Store::open(base.path().join("other"), root)?;
    assert!(other.due(&restored, now)?.is_some());
    Ok(())
}

#[test]
fn trash_restore_and_delete_keep_attachments_until_purge() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let dir = store.root.join("attachments").join(&id);
    fs::create_dir(&dir)?;
    fs::write(dir.join("a.txt"), "hello")?;
    edit(notes.get_mut(&id).unwrap(), "저장 전 본문");
    for permanent in [false, true] {
        store.trash(&id, notes.get_mut(&id).unwrap())?;
        notes.remove(&id);
        assert_eq!(fs::read_to_string(dir.join("a.txt"))?, "hello");
        let filter = serde_json::from_value(serde_json::json!({"trash":true}))?;
        let page = serde_json::to_value(store.search(&notes, filter)?)?;
        assert_eq!(page["entries"][0]["title"], "저장 전 본문");
        assert!(store.handle_trash("../notes", true).is_err());
        store.handle_trash(&id, permanent)?;
        store.scan(&mut notes)?;
        assert_eq!(notes.contains_key(&id), !permanent);
        assert_eq!(dir.try_exists()?, !permanent);
    }
    Ok(())
}

#[test]
fn prototype_import_retry_and_damaged_file() -> Result<()> {
    let base = tempdir()?;
    let root = base.path().join("vault");
    fs::create_dir(&root)?;
    let mut store = Store::open(base.path().join("local"), root)?;
    let legacy = store.local.join("prototype.json");
    let marker = store.local.join("imported.json");
    let old = BTreeMap::from([("note-0", Note::default()), ("note-1", Note::default())]);
    fs::write(&legacy, serde_json::to_vec(&old)?)?;
    let mut notes = Notes::new();
    store.start(&mut notes)?;
    // As if the first run stopped after creating one note.
    let ids: BTreeMap<String, String> = serde_json::from_slice(&fs::read(&marker)?)?;
    fs::remove_file(
        store
            .root
            .join("notes")
            .join(format!("{}.md", ids["note-1"])),
    )?;
    fs::rename(&marker, store.local.join("importing.json"))?;
    let mut notes = Notes::new();
    store.start(&mut notes)?;
    assert_eq!(notes.keys().collect::<Vec<_>>().len(), 2);
    assert!(ids.values().all(|id| notes.contains_key(id)));

    fs::remove_file(&marker)?;
    fs::write(&legacy, b"{broken")?;
    let mut notes = Notes::new();
    store.start(&mut notes)?;
    assert_eq!(notes.len(), 2);
    assert_eq!(
        fs::read(store.local.join("prototype.json.damaged"))?,
        b"{broken"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn failed_purge_keeps_attachments() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (_base, store, mut notes, id) = setup()?;
    let files = store.root.join("attachments").join(&id);
    fs::create_dir_all(&files)?;
    fs::write(files.join("a.txt"), b"a")?;
    store.trash(&id, notes.get_mut(&id).unwrap())?;
    notes.remove(&id);
    let trash = store.root.join("trash");
    fs::set_permissions(&trash, fs::Permissions::from_mode(0o500))?;
    let result = store.handle_trash(&id, true);
    fs::set_permissions(&trash, fs::Permissions::from_mode(0o700))?;
    assert!(result.is_err());
    assert_eq!(fs::read(files.join("a.txt"))?, b"a");
    Ok(())
}

#[test]
fn crypto_roundtrip_and_wrong_passphrase() -> Result<()> {
    let secret = SecretString::from("correct-horse-battery".to_string());
    let wrong = SecretString::from("wrong-passphrase".to_string());
    let ct = crypto::encrypt_for_test(&secret, b"top-secret-body")?;
    assert!(!ct.windows(15).any(|w| w == b"top-secret-body"));
    assert_eq!(crypto::decrypt(&secret, &ct)?, b"top-secret-body");
    let err = crypto::decrypt(&wrong, &ct).unwrap_err();
    assert_eq!(crypto::map_error(&err), crypto::WRONG_PASSPHRASE);
    Ok(())
}

#[test]
fn encrypted_note_leaves_no_plaintext_in_files_index_or_temp() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let secret_phrase = "DAKPAD_SECRET_9911";
    let attach_secret = "ATTACH_SECRET_8822";
    let dir = store.root.join("attachments").join(&id);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("doc.txt"), attach_secret)?;

    {
        let note = notes.get_mut(&id).unwrap();
        edit(note, &format!("# 비밀 제목\n{secret_phrase}"));
        store.flush(&id, note)?;
    }

    // 평문 → 암호화 전환
    let secret = SecretString::from("pass-9911".to_string());
    {
        let note = notes.get_mut(&id).unwrap();
        let doc = note.disk.as_mut().unwrap();
        doc.text.clone_from(&note.text);
        let ct = crypto::encrypt_for_test(&secret, &doc.plaintext()?)?;
        let age_path = doc.path.with_file_name(format!("{id}.age"));
        atomic(&age_path, &ct, None)?;
        crate::attachments::encrypt_all(&store.root, &id, &secret)?;
        fs::remove_file(&doc.path)?;
        doc.path = age_path;
        doc.hash = crate::document::hash(&ct);
        store
            .passphrases
            .lock()
            .unwrap()
            .insert(id.clone(), secret.clone());
        note.encrypted = true;
        note.dirty = None;
        store.index(note.disk.as_ref().unwrap())?;
    }

    // 해제된 상태에서 편집 후 저장해도 평문이 디스크에 남지 않음
    {
        let note = notes.get_mut(&id).unwrap();
        edit(note, &format!("# 수정된 비밀\n{secret_phrase}_V2"));
        store.flush(&id, note)?;
    }

    // notes/·attachments/·trash/ 모든 파일 바이트 검사 및 임시 파일 잔존 검사
    for sub in ["notes", "attachments", "trash"] {
        let base_dir = store.root.join(sub);
        if !base_dir.exists() {
            continue;
        }
        let mut stack = vec![base_dir];
        while let Some(cur) = stack.pop() {
            for entry in fs::read_dir(cur)? {
                let entry = entry?;
                let p = entry.path();
                if entry.file_type()?.is_dir() {
                    stack.push(p);
                    continue;
                }
                let name = p.file_name().unwrap().to_string_lossy();
                assert!(!name.starts_with(".tmp"), "temp file leaked: {name}");
                assert!(
                    !name.ends_with(".md"),
                    "plaintext .md leaked after encryption: {name}"
                );
                let raw = fs::read(&p)?;
                assert!(
                    !raw.windows(secret_phrase.len())
                        .any(|w| w == secret_phrase.as_bytes()),
                    "note plaintext leaked in {}",
                    p.display()
                );
                assert!(
                    !raw.windows(attach_secret.len())
                        .any(|w| w == attach_secret.as_bytes()),
                    "attachment plaintext leaked in {}",
                    p.display()
                );
            }
        }
    }

    // SQLite DB 파일 전체 바이트 + 검색 결과에서 평문 0건 확인
    let filter = serde_json::from_value(serde_json::json!({"query": secret_phrase}))?;
    let page = serde_json::to_value(store.search(&notes, filter)?)?;
    assert_eq!(page["total"], 0);
    // SQLite 페이지에 이전 평문이 남지 않도록 vacuum 후 파일 바이트 검사
    store.vacuum()?;
    let db_bytes = fs::read(store.local.join("dakpad.sqlite3"))?;
    assert!(
        !db_bytes
            .windows(secret_phrase.len())
            .any(|w| w == secret_phrase.as_bytes()),
        "plaintext leaked in sqlite db"
    );

    // 복호화 후 평문 및 첨부 복원, 재색인 확인
    {
        let note = notes.get_mut(&id).unwrap();
        let doc = note.disk.as_mut().unwrap();
        let raw = crypto::decrypt(&secret, &fs::read(&doc.path)?)?;
        doc.set_plaintext(&raw)?;
        let old = doc.path.clone();
        doc.path = doc.path.with_file_name(format!("{id}.md"));
        doc.hash.clear();
        doc.write()?;
        crate::attachments::decrypt_all(&store.root, &id, &secret)?;
        fs::remove_file(old)?;
        store.passphrases.lock().unwrap().remove(&id);
        note.encrypted = false;
        store.index(note.disk.as_ref().unwrap())?;
    }
    assert_eq!(fs::read_to_string(dir.join("doc.txt"))?, attach_secret);
    let filter = serde_json::from_value(serde_json::json!({"query": secret_phrase}))?;
    let page = serde_json::to_value(store.search(&notes, filter)?)?;
    assert_eq!(page["total"], 1);
    Ok(())
}

#[test]
fn encrypted_note_trash_restore_and_purge() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let secret = SecretString::from("trash-pass".to_string());
    let dir = store.root.join("attachments").join(&id);
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("f.txt"), b"secret-file")?;

    {
        let note = notes.get_mut(&id).unwrap();
        let doc = note.disk.as_mut().unwrap();
        let ct = crypto::encrypt_for_test(&secret, &doc.plaintext()?)?;
        let age_path = doc.path.with_file_name(format!("{id}.age"));
        atomic(&age_path, &ct, None)?;
        crate::attachments::encrypt_all(&store.root, &id, &secret)?;
        fs::remove_file(&doc.path)?;
        doc.path = age_path;
        doc.hash = crate::document::hash(&ct);
        note.encrypted = true;
        store.index(note.disk.as_ref().unwrap())?;
    }

    for permanent in [false, true] {
        store.trash(&id, notes.get_mut(&id).unwrap())?;
        notes.remove(&id);
        assert!(store.root.join("trash").join(format!("{id}.age")).is_file());
        assert!(dir.join("f.txt.age").is_file());
        let filter = serde_json::from_value(serde_json::json!({"trash": true}))?;
        let page = serde_json::to_value(store.search(&notes, filter)?)?;
        assert_eq!(page["entries"][0]["encrypted"], true);
        assert_eq!(page["entries"][0]["title"], "");
        store.handle_trash(&id, permanent)?;
        store.scan(&mut notes)?;
        assert_eq!(notes.contains_key(&id), !permanent);
        assert_eq!(dir.try_exists()?, !permanent);
    }
    Ok(())
}

#[test]
fn scan_recovers_when_encrypted_note_is_replaced_externally() -> Result<()> {
    let (_base, store, mut notes, id) = setup()?;
    let secret = SecretString::from("session-pass-7742".to_string());
    let stranger = SecretString::from("other-pass-3318".to_string());

    // 평문 → 암호화 전환 후 세션 암호 보관
    {
        let note = notes.get_mut(&id).unwrap();
        edit(note, "# 비밀");
        store.flush(&id, note)?;
        let doc = note.disk.as_mut().unwrap();
        doc.text.clone_from(&note.text);
        let ct = crypto::encrypt_for_test(&secret, &doc.plaintext()?)?;
        let age_path = doc.path.with_file_name(format!("{id}.age"));
        atomic(&age_path, &ct, None)?;
        fs::remove_file(&doc.path)?;
        doc.path = age_path;
        doc.hash = crate::document::hash(&ct);
        note.encrypted = true;
        note.dirty = None;
        store.index(note.disk.as_ref().unwrap())?;
        store.passphrases.lock().unwrap().insert(id.clone(), secret);
    }

    // 같은 폴더의 평문 메모 하나를 더 만든다
    let other_id = crate::document::new_id();
    let mut other = Note::default();
    store.create(&other_id, &mut other)?;
    notes.insert(other_id.clone(), other);

    // 암호화 메모를 외부에서 다른 암호의 암호문으로 덮어쓴다
    let age_path = store.root.join("notes").join(format!("{id}.age"));
    let foreign = crypto::encrypt_for_test(&stranger, b"foreign-body")?;
    fs::write(&age_path, foreign)?;
    // 인접 평문 메모도 외부에서 변경해 두어 스캔이 계속 진행되는지 확인한다
    let md_path = store.root.join("notes").join(format!("{other_id}.md"));
    let mut external = fs::read_to_string(&md_path)?;
    external.push_str("external edit\n");
    fs::write(&md_path, external)?;

    let changed = store.scan(&mut notes)?;
    assert!(changed.contains(&id));
    assert!(changed.contains(&other_id));

    // 덮어써진 메모는 세션 암호가 사라지고 잠금 상태로 전환된다
    assert!(store.passphrase(&id).is_none());
    let note = notes.get(&id).unwrap();
    assert!(note.text.is_empty());
    assert!(note.encrypted);
    let doc = note.disk.as_ref().unwrap();
    assert!(doc.text.is_empty());
    assert!(doc.meta.is_null());
    // 나머지 스캔은 정상 완료되어 인접 평문 메모의 변경이 반영된다
    assert!(notes
        .get(&other_id)
        .unwrap()
        .text
        .ends_with("external edit\n"));
    Ok(())
}
