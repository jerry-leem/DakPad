use crate::notes::Color;
use anyhow::{ensure, Result};
use chrono::{Local, SecondsFormat};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use ulid::Ulid;
use yaml_serde::Value;

pub fn new_id() -> String {
    Ulid::generate().to_string()
}

fn hash(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn atomic(path: &Path, data: &[u8], expected: Option<&str>) -> Result<bool> {
    let dir = path.parent().unwrap();
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    #[cfg(test)]
    crate::storage::tests::before_replace(path);
    if let Some(previous) = expected {
        if !matches_hash(path, previous)? {
            return Ok(false);
        }
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    Ok(true)
}

pub fn matches_hash(path: &Path, expected: &str) -> Result<bool> {
    Ok(path.try_exists()? && !path.is_symlink() && hash(&fs::read(path)?) == expected)
}

#[derive(Clone, Debug)]
pub struct Document {
    pub id: String,
    pub path: PathBuf,
    pub hash: String,
    pub text: String,
    pub meta: Value,
    crlf: bool,
}

fn created() -> Value {
    Value::String(Local::now().to_rfc3339_opts(SecondsFormat::Secs, false))
}

fn parse(text: &str) -> Option<(Value, &str)> {
    if text.lines().next() != Some("---") {
        return Some((Value::Mapping(Default::default()), text));
    }
    let rest = text.strip_prefix("---\n")?;
    let mut end = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let meta: Value = yaml_serde::from_str(&rest[..end]).ok()?;
            let meta = if meta.is_null() && rest[..end].trim().is_empty() {
                Value::Mapping(Default::default())
            } else {
                meta
            };
            if !meta.is_mapping()
                || meta
                    .get("id")
                    .is_some_and(|id| id.as_str().and_then(|s| s.parse::<Ulid>().ok()).is_none())
                || meta.get("created").is_some_and(|s| {
                    s.as_str()
                        .and_then(|v| chrono::DateTime::parse_from_rfc3339(v).ok())
                        .is_none()
                })
                || meta.get("readonly").is_some_and(|v| !v.is_bool())
                || meta.get("tags").is_some_and(|v| {
                    !v.as_sequence()
                        .is_some_and(|a| a.iter().all(Value::is_string))
                })
            {
                return None;
            }
            return Some((meta, &rest[end + line.len()..]));
        }
        end += line.len();
    }
    None
}

impl Document {
    pub fn new(dir: &Path, id: &str, text: String, color: Color) -> Self {
        let mut meta = yaml_serde::to_value(serde_json::json!({
            "id":id,"tags":[],"color":color,"font":null,"readonly":false
        }))
        .unwrap();
        meta["created"] = created();
        Self {
            id: id.into(),
            path: dir.join(format!("{id}.md")),
            hash: String::new(),
            text,
            meta,
            crlf: false,
        }
    }

    pub fn read(path: PathBuf) -> Result<Self> {
        Self::load(path, true)
    }

    pub fn read_trash(path: PathBuf) -> Result<Self> {
        Self::load(path, false)
    }

    fn load(path: PathBuf, import: bool) -> Result<Self> {
        let raw = fs::read(&path)?;
        let digest = hash(&raw);
        let source = String::from_utf8_lossy(&raw);
        let crlf = source.contains("\r\n");
        let normalized = source.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let parsed = std::str::from_utf8(&raw)
            .ok()
            .and_then(|_| parse(&normalized));
        let Some((mut meta, text)) = parsed else {
            return Ok(Self {
                id: format!("invalid-{}", hash(path.to_string_lossy().as_bytes())),
                path,
                hash: digest,
                text: source.into_owned(),
                meta: Value::Null,
                crlf,
            });
        };
        let missing_id = meta.get("id").is_none();
        let missing_date = meta.get("created").is_none();
        let id = meta["id"]
            .as_str()
            .map_or_else(new_id, |s| s.to_ascii_uppercase());
        if missing_id {
            meta["id"] = Value::String(id.clone());
        }
        if missing_date {
            meta["created"] = created();
        }
        let mut doc = Self {
            id,
            path,
            hash: digest,
            text: text.into(),
            meta,
            crlf,
        };
        if import && (missing_id || missing_date) {
            ensure!(doc.write()?, "changed during import");
        }
        if import && missing_id {
            doc.canonicalize()?;
        }
        Ok(doc)
    }

    pub fn canonicalize(&mut self) -> Result<()> {
        let target = self.path.with_file_name(format!("{}.md", self.id));
        if self.path != target && !target.try_exists()? {
            ensure!(
                matches_hash(&self.path, &self.hash)?,
                "changed before rename"
            );
            atomic(&target, &fs::read(&self.path)?, None)?;
            ensure!(
                matches_hash(&self.path, &self.hash)?,
                "changed during rename"
            );
            fs::remove_file(&self.path)?;
            self.path = target;
        }
        Ok(())
    }

    pub fn color(&self) -> Color {
        yaml_serde::from_value(self.meta["color"].clone()).unwrap_or_default()
    }

    pub fn set_color(&mut self, color: Color) {
        if color != self.color() {
            self.meta["color"] = yaml_serde::to_value(color).unwrap();
        }
    }

    pub fn write(&mut self) -> Result<bool> {
        ensure!(self.meta.is_mapping(), "invalid front matter");
        let header = yaml_serde::to_string(&self.meta)?;
        let mut data = format!("---\n{header}---\n{}", self.text);
        if self.crlf {
            data = data.replace('\n', "\r\n");
        }
        let expected = (!self.hash.is_empty()).then_some(self.hash.as_str());
        if !atomic(&self.path, data.as_bytes(), expected)? {
            return Ok(false);
        }
        self.hash = hash(data.as_bytes());
        Ok(true)
    }

    pub fn fork(&self, root: &Path) -> Result<Self> {
        let mut copy = self.clone();
        copy.id = new_id();
        copy.meta["id"] = Value::String(copy.id.clone());
        copy.path = self.path.with_file_name(format!("{}.md", copy.id));
        copy.hash.clear();
        copy.text = copy.text.replace(
            &format!("attachments/{}/", self.id),
            &format!("attachments/{}/", copy.id),
        );
        let attachments = root.join("attachments");
        let from = attachments.join(&self.id);
        if from.try_exists()? {
            copy_tree(&from, &attachments.join(&copy.id))?;
        }
        copy.write()?;
        Ok(copy)
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    ensure!(!from.is_symlink(), "invalid attachment");
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &dest)?;
        } else {
            ensure!(kind.is_file(), "invalid attachment");
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}
