use super::*;
use crate::alarm;
use chrono::{Local, NaiveDateTime};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct Entry {
    id: String,
    title: String,
    mtime: i64,
    tags: Vec<String>,
    alarm: Option<String>,
    hidden: bool,
    encrypted: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Filter {
    query: String,
    tag: Option<String>,
    alarms: bool,
    trash: bool,
    alphabetical: bool,
    offset: usize,
}

#[derive(Serialize)]
pub struct Page {
    entries: Vec<Entry>,
    tags: BTreeSet<String>,
    total: usize,
}

fn tags(doc: &Document) -> Vec<String> {
    doc.meta["tags"]
        .as_sequence()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .map(|s| s.nfc().collect())
        .collect()
}

fn alarm_time(doc: &Document) -> Option<&str> {
    doc.meta["alarm"]["at"].as_str()
}

impl Store {
    pub fn search(&self, notes: &Notes, filter: Filter) -> Result<Page> {
        let query: String = filter.query.trim().nfc().collect();
        let mut entries = Vec::new();
        let mut all_tags = BTreeSet::new();
        if filter.trash {
            ensure!(fs::symlink_metadata(self.root.join("trash"))?.is_dir());
            for item in fs::read_dir(self.root.join("trash"))? {
                let item = item?;
                let path = item.path();
                if !item.file_type()?.is_file()
                    || path.extension().is_none_or(|s| s != "md" && s != "age")
                {
                    continue;
                }
                let Some(id) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| s.parse::<ulid::Ulid>().is_ok())
                else {
                    continue;
                };
                let doc = Document::read_trash(path.clone())?;
                if doc.id != id {
                    continue;
                }
                let labels = tags(&doc);
                let body = format!("{}\n{}", doc.text, labels.join(" "))
                    .nfc()
                    .collect::<String>();
                if !body.to_lowercase().contains(&query.to_lowercase()) {
                    continue;
                }
                entries.push(Entry {
                    id: id.into(),
                    title: doc.text.lines().next().unwrap_or_default().into(),
                    mtime: item
                        .metadata()?
                        .modified()?
                        .duration_since(UNIX_EPOCH)?
                        .as_millis() as i64,
                    tags: labels,
                    alarm: None,
                    hidden: self.restore(id)?.content_hidden,
                    encrypted: doc.encrypted(),
                });
            }
        } else {
            let (sql,term) = match query.chars().count() {
                0 => ("SELECT note_id,title,mtime FROM note_index WHERE ?1='' ",query),
                1|2 => ("SELECT i.note_id,i.title,i.mtime FROM note_fts f JOIN note_index i ON i.rowid=f.rowid
                    WHERE instr(lower(f.body),lower(?1)) OR instr(lower(f.tags),lower(?1))",query),
                _ => ("SELECT i.note_id,i.title,i.mtime FROM note_fts JOIN note_index i ON i.rowid=note_fts.rowid
                    WHERE note_fts MATCH ?1",format!("\"{}\"",query.replace('"',"\"\""))),
            };
            let mut stmt = self.db.prepare(sql)?;
            let mut rows = stmt.query([term])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let Some(note) = notes.get(&id) else { continue };
                let Some(doc) = &note.disk else { continue };
                let alarm = alarm_time(doc).map(str::to_owned);
                if filter.alarms && alarm.is_none() {
                    continue;
                }
                let labels = tags(doc);
                if filter.tag.as_ref().is_some_and(|tag| !labels.contains(tag)) {
                    continue;
                }
                entries.push(Entry {
                    id,
                    title: row.get(1)?,
                    mtime: row.get(2)?,
                    tags: labels,
                    alarm,
                    hidden: note.content_hidden,
                    encrypted: note.encrypted,
                });
            }
            for doc in notes
                .values()
                .filter(|n| !n.encrypted)
                .filter_map(|n| n.disk.as_ref())
            {
                all_tags.extend(tags(doc));
            }
        }
        for entry in &mut entries {
            // Hidden and encrypted entries never expose content, even while an
            // encrypted note is unlocked in memory.
            if entry.hidden || entry.encrypted {
                entry.title.clear();
                entry.tags.clear();
            }
        }
        if filter.alphabetical {
            entries.sort_by(|a, b| a.title.cmp(&b.title).then(a.id.cmp(&b.id)));
        } else {
            entries.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(a.id.cmp(&b.id)));
        }
        let total = entries.len();
        Ok(Page {
            entries: entries.into_iter().skip(filter.offset).take(100).collect(),
            tags: all_tags,
            total,
        })
    }

    pub fn trash(&self, id: &str, note: &mut Note) -> Result<()> {
        ensure!(!note.composing && note.conflict.is_none() && id.parse::<ulid::Ulid>().is_ok());
        self.flush(id, note)?;
        ensure!(note.conflict.is_none());
        let doc = note.disk.as_ref().unwrap();
        let dir = self.root.join("trash");
        ensure!(fs::symlink_metadata(&dir)?.is_dir());
        let ext = if doc.encrypted() { "age" } else { "md" };
        move_file(doc, dir.join(format!("{id}.{ext}")))?;
        self.db
            .execute("DELETE FROM note_index WHERE note_id=?", [id])?;
        self.db
            .execute("DELETE FROM note_fts WHERE note_id=?", [id])?;
        Ok(())
    }

    pub fn handle_trash(&self, id: &str, permanent: bool) -> Result<()> {
        ensure!(id.parse::<ulid::Ulid>().is_ok());
        let dir = self.root.join("trash");
        ensure!(fs::symlink_metadata(&dir)?.is_dir());
        // An encrypted note keeps its `.age` name through the trash.
        let path = ["md", "age"]
            .iter()
            .map(|ext| dir.join(format!("{id}.{ext}")))
            .find(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_file()))
            .unwrap_or_else(|| dir.join(format!("{id}.md")));
        ensure!(fs::symlink_metadata(&path)?.is_file());
        let file_name = path
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("invalid trash file"))?
            .to_owned();
        let doc = Document::read_trash(path)?;
        ensure!(doc.id == id);
        let active = self.root.join("notes");
        ensure!(fs::symlink_metadata(&active)?.is_dir());
        let target = active.join(file_name);
        ensure!(!target.try_exists()?);
        if !permanent {
            return move_file(&doc, target);
        }
        let attachments = self.root.join("attachments");
        ensure!(fs::symlink_metadata(&attachments)?.is_dir());
        let files = attachments.join(id);
        ensure!(matches_hash(&doc.path, &doc.hash)? && !files.is_symlink());
        // The note goes first: if this fails, its attachments are still there.
        fs::remove_file(doc.path)?;
        if files.try_exists()? {
            fs::remove_dir_all(files)?;
        }
        self.db
            .execute("DELETE FROM window_state WHERE note_id=?", [id])?;
        self.db
            .execute("DELETE FROM alarm_ack WHERE note_id=?", [id])?;
        Ok(())
    }

    pub fn due(
        &self,
        notes: &Notes,
        now: NaiveDateTime,
    ) -> Result<Option<(String, String, String)>> {
        for (id, note) in notes {
            if note.encrypted {
                continue;
            }
            let Some(doc) = &note.disk else { continue };
            let Some(at) = alarm_time(doc).and_then(|s| s.parse().ok()) else {
                continue;
            };
            let repeat = doc.meta["alarm"]["repeat"].as_str().unwrap_or("none");
            let Some(latest) = alarm::latest(at, repeat, now) else {
                continue;
            };
            let stamp = latest.to_string();
            let seen: bool = self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM alarm_ack WHERE note_id=? AND alarm_at=?)",
                params![id, stamp],
                |r| r.get(0),
            )?;
            if !seen {
                let title = if note.content_hidden {
                    ""
                } else {
                    note.text.lines().next().unwrap_or_default()
                };
                return Ok(Some((id.clone(), stamp, title.to_owned())));
            }
        }
        Ok(None)
    }

    pub fn acknowledge(&self, id: &str, stamp: &str) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO alarm_ack VALUES(?,?,?)",
            params![id, stamp, Local::now().to_rfc3339()],
        )?;
        Ok(())
    }
}

fn move_file(doc: &Document, target: PathBuf) -> Result<()> {
    ensure!(matches_hash(&doc.path, &doc.hash)?);
    let data = fs::read(&doc.path)?;
    ensure!(matches_hash(&doc.path, &doc.hash)?);
    atomic(&target, &data, None)?;
    ensure!(matches_hash(&doc.path, &doc.hash)?);
    fs::remove_file(&doc.path)?;
    Ok(())
}
