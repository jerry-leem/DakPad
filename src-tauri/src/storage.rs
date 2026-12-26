use crate::{
    crypto,
    document::{atomic, hash, matches_hash, new_id, Document},
    notes::Note,
};
use age::secrecy::SecretString;
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::PathBuf, sync::Mutex, time::UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

type Notes = BTreeMap<String, Note>;

mod library;
pub use library::*;

pub struct Store {
    pub root: PathBuf,
    pub local: PathBuf,
    db: Connection,
    /// Passphrases held for the current session only, keyed by note id.
    /// Cleared on lock and never written to disk.
    pub passphrases: Mutex<BTreeMap<String, SecretString>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Choice {
    First,
    Second,
    Both,
}

impl Store {
    pub fn open(local: PathBuf, root: PathBuf) -> Result<Self> {
        fs::create_dir_all(&local)?;
        let root = root.canonicalize()?;
        let local = local.canonicalize()?;
        ensure!(
            !local.starts_with(&root) && !root.starts_with(&local),
            "overlapping folders"
        );
        for name in ["notes", "trash", "attachments"] {
            let dir = root.join(name);
            ensure!(!dir.is_symlink(), "invalid folder");
            fs::create_dir_all(dir)?;
        }
        let db = Connection::open(local.join("dakpad.sqlite3"))?;
        db.execute_batch("
            CREATE TABLE IF NOT EXISTS window_state (
                note_id TEXT PRIMARY KEY, x INTEGER, y INTEGER, width REAL, height REAL,
                folded INTEGER, always_on_top INTEGER, visible INTEGER, content_hidden INTEGER DEFAULT 0);
            CREATE TABLE IF NOT EXISTS note_index (
                note_id TEXT PRIMARY KEY, path TEXT, title TEXT, mtime INTEGER, content_hash TEXT,
                encrypted INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS alarm_ack (
                note_id TEXT PRIMARY KEY, alarm_at TEXT, acknowledged_at TEXT);
            CREATE VIRTUAL TABLE IF NOT EXISTS note_fts USING fts5(
                note_id UNINDEXED, title, body, tags, tokenize='trigram');
        ")?;
        let column: i64 = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('note_index') WHERE name='encrypted'",
            [],
            |row| row.get(0),
        )?;
        if column == 0 {
            db.execute(
                "ALTER TABLE note_index ADD COLUMN encrypted INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(Self {
            local,
            root,
            db,
            passphrases: Mutex::default(),
        })
    }

    /// The session passphrase for a note, if it is currently unlocked.
    pub fn passphrase(&self, id: &str) -> Option<SecretString> {
        self.passphrases.lock().unwrap().get(id).cloned()
    }

    /// Reclaim freed SQLite pages so wiped plaintext cannot linger in the file.
    pub fn vacuum(&self) -> Result<()> {
        self.db.execute_batch("VACUUM;")?;
        Ok(())
    }

    pub fn start(&mut self, notes: &mut Notes) -> Result<()> {
        let prototype = self.local.join("prototype.json");
        let marker = self.local.join("imported.json");
        if prototype.try_exists()? && !marker.try_exists()? {
            self.import_prototype(&prototype, &marker)?;
        }
        self.db
            .execute_batch("DELETE FROM note_index; DELETE FROM note_fts;")?;
        self.scan(notes)?;
        if notes.is_empty() {
            let id = new_id();
            let mut note = Note::default();
            self.create(&id, &mut note)?;
            notes.insert(id, note);
        }
        Ok(())
    }

    fn import_prototype(
        &self,
        prototype: &std::path::Path,
        marker: &std::path::Path,
    ) -> Result<()> {
        let Ok(old) = serde_json::from_slice::<Notes>(&fs::read(prototype)?) else {
            // A damaged file must not stop the app. Keep its bytes for recovery.
            fs::rename(prototype, prototype.with_extension("json.damaged"))?;
            return Ok(());
        };
        // IDs are saved first, so a retry after a failure does not duplicate notes.
        let plan = self.local.join("importing.json");
        let ids: BTreeMap<String, String> = if plan.try_exists()? {
            serde_json::from_slice(&fs::read(&plan)?)?
        } else {
            let ids = old.keys().map(|key| (key.clone(), new_id())).collect();
            atomic(&plan, &serde_json::to_vec(&ids)?, None)?;
            ids
        };
        for (key, mut note) in old {
            let Some(id) = ids.get(&key) else { continue };
            if self
                .root
                .join("notes")
                .join(format!("{id}.md"))
                .try_exists()?
            {
                self.window(id, &note)?;
            } else {
                self.create(id, &mut note)?;
            }
        }
        atomic(marker, &serde_json::to_vec(&ids)?, None)?;
        fs::remove_file(plan)?;
        Ok(())
    }

    pub fn create(&self, id: &str, note: &mut Note) -> Result<()> {
        let mut doc = Document::new(&self.root.join("notes"), id, note.text.clone(), note.color);
        doc.write()?;
        self.index(&doc)?;
        note.disk = Some(doc);
        self.window(id, note)
    }

    fn restore(&self, id: &str) -> Result<Note> {
        Ok(self.db.query_row(
            "SELECT x,y,width,height,folded,always_on_top,visible,content_hidden FROM window_state WHERE note_id=?",
            [id],|row| {
                let x:Option<i32>=row.get(0)?;
                let y:Option<i32>=row.get(1)?;
                Ok(Note { position:x.zip(y), width:row.get(2)?,height:row.get(3)?,
                    folded:row.get(4)?,pinned:row.get(5)?,visible:row.get(6)?,content_hidden:row.get(7)?,..Note::default() })
            }).optional()?.unwrap_or_else(|| Note { visible: false, opened:false, ..Note::default() }))
    }

    fn window(&self, id: &str, note: &Note) -> Result<()> {
        self.db.execute(
            "INSERT INTO window_state(note_id,x,y,width,height,folded,always_on_top,visible,content_hidden)
            VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(note_id) DO UPDATE SET
            x=excluded.x,y=excluded.y,width=excluded.width,height=excluded.height,
            folded=excluded.folded,always_on_top=excluded.always_on_top,visible=excluded.visible,
            content_hidden=excluded.content_hidden",
            params![
                id,
                note.position.map(|p| p.0),
                note.position.map(|p| p.1),
                note.width,
                note.height,
                note.folded,
                note.pinned,
                note.visible,
                note.content_hidden
            ],
        )?;
        Ok(())
    }

    pub fn index(&self, doc: &Document) -> Result<()> {
        let mtime = doc
            .path
            .metadata()?
            .modified()?
            .duration_since(UNIX_EPOCH)?
            .as_millis() as i64;
        // An encrypted note is indexed as an empty row: no plaintext ever
        // reaches the database, and any earlier plaintext row is overwritten.
        let (title, body, tags) = if doc.encrypted() {
            (String::new(), String::new(), String::new())
        } else {
            let body: String = doc.text.nfc().collect();
            let title = body.lines().next().unwrap_or_default().to_string();
            let tags = doc.meta["tags"]
                .as_sequence()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .nfc()
                .collect::<String>();
            (title, body, tags)
        };
        let transaction = if self.db.is_autocommit() {
            Some(self.db.unchecked_transaction()?)
        } else {
            None
        };
        self.db.execute(
            "INSERT INTO note_index VALUES(?,?,?,?,?,?) ON CONFLICT(note_id) DO UPDATE SET
             path=excluded.path,title=excluded.title,mtime=excluded.mtime,content_hash=excluded.content_hash,
             encrypted=excluded.encrypted",
            params![
                doc.id,
                doc.path.to_string_lossy(),
                title,
                mtime,
                doc.hash,
                doc.encrypted() as i64
            ],
        )?;
        self.db.execute(
            "INSERT OR REPLACE INTO note_fts(rowid,note_id,title,body,tags)
             SELECT rowid, note_id, ?, ?, ? FROM note_index WHERE note_id=?",
            params![title, body, tags, doc.id],
        )?;
        if let Some(tx) = transaction {
            tx.commit()?;
        }
        Ok(())
    }

    pub fn flush(&self, id: &str, note: &mut Note) -> Result<()> {
        if note.dirty.is_some() && !note.composing {
            let mut doc = note.disk.clone().unwrap();
            if doc.encrypted() {
                self.flush_encrypted(id, note, &mut doc)?;
            } else {
                doc.text.clone_from(&note.text);
                doc.set_color(note.color);
                if !doc.write()? {
                    // Keep the unsaved version on disk too, even if the app exits before a decision.
                    let other = if doc.path.try_exists()? {
                        ensure!(!doc.path.is_symlink(), "invalid note");
                        Some(Document::read(doc.path.clone())?)
                    } else {
                        None
                    };
                    doc.path = doc.path.with_file_name(format!("{}-{}.md", id, new_id()));
                    doc.hash.clear();
                    doc.write()?;
                    note.conflict = other.filter(|d| d.id == id);
                }
            }
            note.disk = Some(doc);
            self.index(note.disk.as_ref().unwrap())?;
            note.dirty = None;
        }
        if note.opened {
            self.window(id, note)?;
        }
        Ok(())
    }

    /// Re-encrypt the full plaintext (front matter and body) with the session
    /// passphrase and write only ciphertext through `atomic`, so no plaintext
    /// reaches a temp file. A locked note holds no writable text, so nothing
    /// is written.
    fn flush_encrypted(&self, id: &str, note: &mut Note, doc: &mut Document) -> Result<()> {
        let Some(secret) = self.passphrase(id) else {
            return Ok(());
        };
        doc.text.clone_from(&note.text);
        doc.set_color(note.color);
        let ciphertext = crypto::encrypt(&secret, &doc.plaintext()?)?;
        if !atomic(&doc.path, &ciphertext, Some(&doc.hash))? {
            // Keep the changed version on disk too, even if the app exits
            // before a decision.
            let other = if doc.path.try_exists()? {
                ensure!(!doc.path.is_symlink(), "invalid note");
                Some(Document::read(doc.path.clone())?)
            } else {
                None
            };
            doc.path = doc.path.with_file_name(format!("{}-{}.age", id, new_id()));
            doc.hash.clear();
            atomic(&doc.path, &ciphertext, None)?;
            note.conflict = other.filter(|d| d.id == id);
        } else {
            doc.hash = hash(&ciphertext);
        }
        Ok(())
    }

    pub fn scan(&self, notes: &mut Notes) -> Result<Vec<String>> {
        let mut groups: BTreeMap<String, Vec<Document>> = BTreeMap::new();
        let mut paths = Vec::new();
        for entry in fs::read_dir(self.root.join("notes"))? {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|e| e == "md" || e == "age")
            {
                paths.push(entry.path());
            }
        }
        paths.sort();
        for path in paths {
            let doc = Document::read(path)?;
            groups.entry(doc.id.clone()).or_default().push(doc);
        }
        let mut changed = Vec::new();
        let mut flushed = Vec::new();
        for (id, note) in notes.iter_mut() {
            if note.composing {
                groups.remove(id);
                continue;
            }
            let Some(old) = &note.disk else { continue };
            let same = groups.get(id).is_some_and(|docs| {
                docs.iter()
                    .any(|d| d.path == old.path && d.hash == old.hash)
            });
            if note.dirty.is_some() && (!same || groups[id].len() > 1) {
                self.flush(id, note)?;
                flushed.push(id.clone());
                continue;
            }
            if !groups.contains_key(id) {
                self.db
                    .execute("DELETE FROM note_index WHERE note_id=?", [id])?;
                self.db
                    .execute("DELETE FROM note_fts WHERE note_id=?", [id])?;
                changed.push(id.clone());
            }
        }
        if !flushed.is_empty() {
            flushed.extend(self.scan(notes)?);
            return Ok(flushed);
        }
        for id in &changed {
            notes.remove(id);
        }
        let tx = self.db.unchecked_transaction()?;
        for (id, mut docs) in groups {
            let current = notes.get(&id);
            let previous = current.and_then(|n| n.disk.as_ref());
            let dir = self.root.join("notes");
            // Prefer the canonical `{id}.md`; a fresh launch of an encrypted
            // note has no previous disk state, so fall back to `{id}.age`.
            let canonical = [format!("{id}.md"), format!("{id}.age")]
                .iter()
                .map(|name| dir.join(name))
                .find(|p| docs.iter().any(|d| &d.path == p))
                .unwrap_or_else(|| dir.join(format!("{id}.md")));
            let preferred = previous.map_or(canonical.as_path(), |d| d.path.as_path());
            let i = docs.iter().position(|d| d.path == preferred).unwrap_or(0);
            let mut first = docs.remove(i);
            let other = docs.into_iter().next();
            if previous.is_some_and(|d| d.hash == first.hash && d.path == first.path)
                && current
                    .and_then(|n| n.conflict.as_ref())
                    .map(|d| (&d.path, &d.hash))
                    == other.as_ref().map(|d| (&d.path, &d.hash))
            {
                continue;
            }
            self.index(&first)?;
            let mut note = match notes.remove(&id) {
                Some(n) => n,
                None => self.restore(&id)?,
            };
            // While a passphrase is held, re-read the ciphertext so a change
            // made outside the app is picked up; the decrypted view lives only
            // in memory. A locked note keeps empty text and null front matter.
            // A file replaced externally cannot decrypt with the session
            // secret: drop the stale passphrase, keep the note locked, and let
            // the rest of the scan finish instead of aborting on one bad file.
            if first.encrypted() {
                if let Some(secret) = self.passphrase(&id) {
                    let result = fs::read(&first.path)
                        .map_err(anyhow::Error::from)
                        .and_then(|raw| crypto::decrypt(&secret, &raw))
                        .and_then(|raw| first.set_plaintext(&raw));
                    if result.is_err() {
                        self.passphrases.lock().unwrap().remove(&id);
                        first.text.clear();
                        first.meta = yaml_serde::Value::Null;
                    }
                }
            }
            note.text.clone_from(&first.text);
            note.encrypted = first.encrypted();
            if !first.encrypted() {
                note.color = first.color();
            }
            // Invalid plaintext opens so the user can repair it; an encrypted
            // note opens on demand instead, so a locked note never forces a
            // window at launch.
            if (!first.encrypted() && first.meta.is_null()) || other.is_some() {
                note.opened = true;
                note.visible = true;
                note.folded = false;
            }
            note.disk = Some(first);
            note.conflict = other;
            notes.insert(id.clone(), note);
            changed.push(id);
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn resolve(&self, note: &Note, choice: Choice, versions: &[String; 2]) -> Result<()> {
        let first = note.disk.as_ref().unwrap();
        let second = note
            .conflict
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("no conflict"))?;
        ensure!(
            first.hash == versions[0]
                && second.hash == versions[1]
                && matches_hash(&first.path, &first.hash)?
                && matches_hash(&second.path, &second.hash)?,
            "conflict changed"
        );
        let mut forked = None;
        let (mut keep, discard) = match choice {
            Choice::First => (first.clone(), second),
            Choice::Second => (second.clone(), first),
            Choice::Both => {
                let copy = second.fork(&self.root, self.passphrase(&first.id).as_ref())?;
                self.window(&copy.id, note)?;
                forked = Some(copy);
                (first.clone(), second)
            }
        };
        if !(matches_hash(&discard.path, &discard.hash)? && matches_hash(&keep.path, &keep.hash)?) {
            // The user has to choose again, so the copy made for this choice is removed.
            if let Some(copy) = forked {
                let files = self.root.join("attachments").join(&copy.id);
                if files.try_exists()? {
                    fs::remove_dir_all(files)?;
                }
                fs::remove_file(&copy.path)?;
                self.db
                    .execute("DELETE FROM window_state WHERE note_id=?", [&copy.id])?;
            }
            anyhow::bail!("changed before resolution");
        }
        fs::remove_file(&discard.path)?;
        keep.canonicalize()?;
        Ok(())
    }
}

#[cfg(test)]
pub mod tests;
