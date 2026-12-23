use anyhow::{ensure, Result};
use chrono::{Local, NaiveDate};
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const BACKUP_PREFIX: &str = "dakpad-backup-";
const BACKUP_SUFFIX: &str = ".zip";
const KEEP_COUNT: usize = 14;

pub fn daily(root: &Path, local: &Path) -> Result<()> {
    let backups = local.join("backups");
    fs::create_dir_all(&backups)?;
    let date = Local::now().date_naive();
    let target = backups.join(format!("{BACKUP_PREFIX}{date}{BACKUP_SUFFIX}"));
    if target.try_exists()? {
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&backups)?;
    let mut writer = ZipWriter::new(io::BufWriter::new(tmp.as_file_mut()));
    let mut count = 0;
    for folder in ["notes", "trash", "attachments"] {
        let dir = root.join(folder);
        ensure!(
            fs::symlink_metadata(&dir)?.is_dir(),
            "invalid backup source"
        );
        count += pack(&dir, folder, folder == "attachments", &mut writer)?;
    }
    writer.finish()?.flush()?;
    tmp.as_file().sync_all()?;
    let mut archive = ZipArchive::new(tmp.reopen()?)?;
    ensure!(archive.len() == count, "incomplete backup");
    for i in 0..count {
        io::copy(&mut archive.by_index(i)?, &mut io::sink())?;
    }
    drop(archive);
    tmp.persist_noclobber(&target)?;
    let mut old = Vec::new();
    for entry in fs::read_dir(backups)? {
        let entry = entry?;
        let path = entry.path();
        if path != target && entry.file_type()?.is_file() && backup_date(&path).is_some() {
            old.push(path);
        }
    }
    old.sort();
    let excess = old.len().saturating_sub(KEEP_COUNT - 1);
    for path in old.into_iter().take(excess) {
        fs::remove_file(path)?;
    }
    Ok(())
}

fn pack(
    dir: &Path,
    prefix: &str,
    recursive: bool,
    writer: &mut ZipWriter<io::BufWriter<&mut File>>,
) -> Result<usize> {
    let mut count = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        let name = format!("{prefix}/{}", entry.file_name().to_string_lossy());
        if recursive && kind.is_dir() {
            count += pack(&path, &name, true, writer)?;
        } else if kind.is_file() && (recursive || path.extension().is_some_and(|e| e == "md")) {
            writer.start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )?;
            io::copy(&mut File::open(path)?, writer)?;
            count += 1;
        }
    }
    Ok(count)
}

fn backup_date(path: &Path) -> Option<NaiveDate> {
    let stem = path
        .file_name()?
        .to_str()?
        .strip_prefix(BACKUP_PREFIX)?
        .strip_suffix(BACKUP_SUFFIX)?;
    let day = NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()?;
    (day.to_string() == stem).then_some(day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::path::PathBuf;

    fn make_root() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for dir in ["notes", "trash", "attachments"] {
            std::fs::create_dir(root.path().join(dir)).unwrap();
        }
        root
    }

    fn write_file(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(path).unwrap();
        file.write_all(contents.as_bytes()).unwrap();
    }

    fn today_target(local: &Path) -> PathBuf {
        let date = Local::now().format("%Y-%m-%d");
        local
            .join("backups")
            .join(format!("{BACKUP_PREFIX}{date}{BACKUP_SUFFIX}"))
    }

    fn archive_names(path: &Path) -> Vec<String> {
        let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut names = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            names.push(entry.name().unwrap().into_owned());
        }
        names.sort();
        names
    }

    #[test]
    fn daily_creates_backup_with_expected_entries() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();
        write_file(&root.path().join("notes/a.md"), "# note a");
        write_file(&root.path().join("trash/b.md"), "old note");
        write_file(&root.path().join("attachments/1/pic.bin"), "\x00\x01\x02");
        write_file(&root.path().join("notes/ignore.txt"), "not markdown");

        daily(root.path(), local.path()).unwrap();

        let target = today_target(local.path());
        assert!(target.exists());
        assert_eq!(
            archive_names(&target),
            vec!["attachments/1/pic.bin", "notes/a.md", "trash/b.md"]
        );

        let mut archive = ZipArchive::new(File::open(&target).unwrap()).unwrap();
        let mut entry = archive.by_name("notes/a.md").unwrap();
        let mut contents = String::new();
        entry.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "# note a");
    }

    #[test]
    fn daily_skips_when_today_backup_exists() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();
        write_file(&root.path().join("notes/a.md"), "x");

        let backups = local.path().join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        let target = today_target(local.path());
        std::fs::write(&target, b"placeholder").unwrap();

        daily(root.path(), local.path()).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"placeholder");
    }

    #[test]
    fn daily_creates_archive_for_empty_root() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();

        daily(root.path(), local.path()).unwrap();

        let target = today_target(local.path());
        assert!(target.exists());
        let archive = ZipArchive::new(File::open(&target).unwrap()).unwrap();
        assert_eq!(archive.len(), 0);
    }

    #[test]
    fn failed_backup_does_not_prune() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();
        let backups = local.path().join("backups");
        fs::create_dir(&backups).unwrap();
        for day in 1..=15 {
            fs::write(
                backups.join(format!("{BACKUP_PREFIX}2025-01-{day:02}.zip")),
                b"previous",
            )
            .unwrap();
        }
        fs::remove_dir(root.path().join("attachments")).unwrap();
        assert!(daily(root.path(), local.path()).is_err());
        assert_eq!(fs::read_dir(backups).unwrap().count(), 15);
        assert!(!today_target(local.path()).exists());
    }

    #[test]
    fn cleanup_keeps_fourteen_most_recent() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();
        let backups = local.path().join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        for day in 1..=15 {
            std::fs::write(
                backups.join(format!("{BACKUP_PREFIX}2026-01-{day:02}{BACKUP_SUFFIX}")),
                b"old",
            )
            .unwrap();
        }

        daily(root.path(), local.path()).unwrap();

        assert!(!backups
            .join(format!("{BACKUP_PREFIX}2026-01-01{BACKUP_SUFFIX}"))
            .exists());
        assert!(!backups
            .join(format!("{BACKUP_PREFIX}2026-01-02{BACKUP_SUFFIX}"))
            .exists());
        assert!(backups
            .join(format!("{BACKUP_PREFIX}2026-01-03{BACKUP_SUFFIX}"))
            .exists());
        assert!(backups
            .join(format!("{BACKUP_PREFIX}2026-01-15{BACKUP_SUFFIX}"))
            .exists());
        assert!(today_target(local.path()).exists());
    }

    #[test]
    fn cleanup_leaves_unrelated_files() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();
        let backups = local.path().join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        std::fs::write(backups.join("user-notes.zip"), b"mine").unwrap();
        std::fs::write(
            backups.join(format!("{BACKUP_PREFIX}2026-13-99{BACKUP_SUFFIX}")),
            b"x",
        )
        .unwrap();

        daily(root.path(), local.path()).unwrap();

        assert!(backups.join("user-notes.zip").exists());
        assert!(backups
            .join(format!("{BACKUP_PREFIX}2026-13-99{BACKUP_SUFFIX}"))
            .exists());
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let root = make_root();
        let local = tempfile::tempdir().unwrap();
        write_file(&root.path().join("notes/a.md"), "a");

        let outside = tempfile::tempdir().unwrap();
        write_file(&outside.path().join("secret.txt"), "secret");
        std::fs::create_dir(root.path().join("attachments/2")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            root.path().join("attachments/2/secret.txt"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("attachments/3")).unwrap();
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            root.path().join("notes/link.md"),
        )
        .unwrap();

        daily(root.path(), local.path()).unwrap();

        let target = today_target(local.path());
        assert_eq!(archive_names(&target), vec!["notes/a.md"]);
    }
}
