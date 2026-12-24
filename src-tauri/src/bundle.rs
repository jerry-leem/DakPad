use std::collections::HashSet;
use std::io::{Cursor, Read, Write};

use anyhow::{anyhow, ensure, Context};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

/// Maximum total size of a bundle, applied to both the packed input and the
/// decompressed output.
pub const MAX_BYTES: usize = 50 * 1024 * 1024;

const MAX_ENTRIES: usize = 200;
const MAX_NAME_BYTES: usize = 200;
const READ_CHUNK: usize = 64 * 1024;

/// A memo copy sent to another PC: the Markdown body plus its attachments.
pub struct Bundle {
    pub note: String,
    pub files: Vec<(String, Vec<u8>)>,
}

/// Packs a bundle into a zip byte stream.
///
/// The note is stored as `note.md` and every attachment as `files/<name>`.
/// The same size caps as [`unpack`] are enforced here.
pub fn pack(bundle: &Bundle) -> anyhow::Result<Vec<u8>> {
    let total: usize = bundle
        .note
        .len()
        .saturating_add(bundle.files.iter().map(|(_, data)| data.len()).sum());
    ensure!(
        total <= MAX_BYTES,
        "bundle content exceeds {MAX_BYTES} bytes"
    );
    ensure!(
        bundle.files.len() + 1 <= MAX_ENTRIES,
        "bundle has more than {MAX_ENTRIES} entries"
    );

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file("note.md", SimpleFileOptions::default())
        .context("failed to add note.md entry")?;
    writer.write_all(bundle.note.as_bytes())?;
    for (name, data) in &bundle.files {
        writer
            .start_file(format!("files/{name}"), SimpleFileOptions::default())
            .context("failed to add attachment entry")?;
        writer.write_all(data)?;
    }
    Ok(writer.finish()?.into_inner())
}

/// Unpacks a zip byte stream produced by [`pack`].
///
/// The input is untrusted, so the sizes declared in zip headers are not
/// trusted: the decompressed byte sum is checked while reading. Attachment
/// names are sanitized with [`safe_name`], and duplicate names
/// (case-insensitively) are rejected.
pub fn unpack(bytes: &[u8]) -> anyhow::Result<Bundle> {
    ensure!(
        bytes.len() <= MAX_BYTES,
        "bundle input exceeds {MAX_BYTES} bytes"
    );

    let mut archive = ZipArchive::new(Cursor::new(bytes)).context("invalid zip bundle")?;
    ensure!(
        archive.len() <= MAX_ENTRIES,
        "bundle has more than {MAX_ENTRIES} entries"
    );

    let mut note: Option<String> = None;
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut total_read: usize = 0;

    for index in 0..archive.len() {
        let mut file = archive.by_index(index)?;
        let entry_name = file.name()?.into_owned();
        let data = read_capped(&mut file, &mut total_read)?;

        if entry_name == "note.md" {
            ensure!(note.is_none(), "bundle has more than one note.md");
            note = Some(String::from_utf8(data).context("note.md is not valid UTF-8")?);
        } else {
            let relative = entry_name
                .strip_prefix("files/")
                .ok_or_else(|| anyhow!("unknown entry in bundle: {entry_name}"))?;
            let name = safe_name(relative)
                .ok_or_else(|| anyhow!("invalid attachment name: {entry_name}"))?;
            ensure!(
                seen_names.insert(name.to_lowercase()),
                "duplicate attachment name: {name}"
            );
            files.push((name, data));
        }
    }

    let note = note.ok_or_else(|| anyhow!("bundle is missing note.md"))?;
    Ok(Bundle { note, files })
}

/// Reads all bytes from `reader`, bailing once the cumulative decompressed
/// size exceeds [`MAX_BYTES`].
fn read_capped(reader: &mut impl Read, total: &mut usize) -> anyhow::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut chunk = [0u8; READ_CHUNK];
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        *total += read;
        ensure!(
            *total <= MAX_BYTES,
            "decompressed bundle exceeds {MAX_BYTES} bytes"
        );
        data.extend_from_slice(&chunk[..read]);
    }
    Ok(data)
}

/// Sanitizes an attachment name so it is safe to use as a file name on any OS.
///
/// - Keeps only the last segment after splitting on `/`, `\` and `:`
/// - Replaces control characters and `< > " | ? *` with `_`
/// - Trims leading and trailing whitespace and dots
/// - Prefixes `_` to Windows reserved names (CON, PRN, AUX, NUL, COM1-9, LPT1-9)
/// - Truncates to at most 200 UTF-8 bytes while keeping the extension
///
/// Returns `None` when the result would be empty.
pub fn safe_name(name: &str) -> Option<String> {
    let last_segment = name.split(['/', '\\', ':']).next_back().unwrap_or(name);

    let mut cleaned: String = last_segment
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    cleaned = cleaned
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_string();
    if cleaned.is_empty() {
        return None;
    }

    if is_windows_reserved(&cleaned) {
        cleaned.insert(0, '_');
    }

    Some(truncate_name(&cleaned, MAX_NAME_BYTES))
}

fn is_windows_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    let upper = base.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    match upper.len() {
        4 => {
            let (prefix, digit) = upper.split_at(3);
            (prefix == "COM" || prefix == "LPT")
                && digit.as_bytes()[0].is_ascii_digit()
                && digit.as_bytes()[0] != b'0'
        }
        _ => false,
    }
}

/// Truncates to at most `max` bytes on a UTF-8 char boundary, keeping the
/// extension when one fits.
fn truncate_name(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_string();
    }
    match name.rfind('.') {
        Some(dot) if name.len() - dot < max => {
            let ext = &name[dot..];
            let stem = truncate_bytes(&name[..dot], max - ext.len());
            format!("{stem}{ext}")
        }
        _ => truncate_bytes(name, max),
    }
}

fn truncate_bytes(s: &str, max: usize) -> String {
    let mut end = max.min(s.len());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn round_trip_preserves_note_and_files() {
        let bundle = Bundle {
            note: "# Memo\n본문 내용\n".to_string(),
            files: vec![
                ("a.txt".to_string(), b"hello".to_vec()),
                ("b.bin".to_string(), vec![0, 1, 255]),
                ("empty.txt".to_string(), Vec::new()),
            ],
        };
        let packed = pack(&bundle).unwrap();
        let unpacked = unpack(&packed).unwrap();
        assert_eq!(unpacked.note, bundle.note);
        assert_eq!(unpacked.files, bundle.files);
    }

    #[test]
    fn traversal_paths_are_reduced_to_last_segment() {
        let bundle = Bundle {
            note: String::new(),
            files: vec![
                ("../../etc/passwd".to_string(), b"x".to_vec()),
                ("..\\windows\\system32\\cmd.exe".to_string(), b"y".to_vec()),
            ],
        };
        let unpacked = unpack(&pack(&bundle).unwrap()).unwrap();
        assert_eq!(unpacked.files[0].0, "passwd");
        assert_eq!(unpacked.files[1].0, "cmd.exe");
    }

    #[test]
    fn safe_name_strips_directories_and_drive_letters() {
        assert_eq!(safe_name("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(
            safe_name("C:\\Users\\me\\doc.txt").as_deref(),
            Some("doc.txt")
        );
        assert_eq!(
            safe_name("/absolute/path/file.md").as_deref(),
            Some("file.md")
        );
        assert_eq!(safe_name("files/..").as_deref(), None);
    }

    #[test]
    fn safe_name_replaces_and_trims_unsafe_characters() {
        assert_eq!(safe_name(""), None);
        assert_eq!(safe_name("   "), None);
        assert_eq!(safe_name("..."), None);
        assert_eq!(safe_name("..a..").as_deref(), Some("a"));
        assert_eq!(
            safe_name("a\u{0}b<c>d\"e|f?g*h").as_deref(),
            Some("a_b_c_d_e_f_g_h")
        );
        assert_eq!(safe_name("\u{1}tab\u{7}").as_deref(), Some("_tab_"));
        assert_eq!(safe_name("report .md ").as_deref(), Some("report .md"));
    }

    #[test]
    fn reserved_windows_names_get_underscore_prefix() {
        for name in [
            "CON", "con.txt", "PRN", "AUX.log", "NUL", "COM1", "com9.doc", "LPT1", "Lpt9.txt",
        ] {
            let safe = safe_name(name).unwrap();
            assert!(safe.starts_with('_'), "{name} -> {safe}");
        }
        assert_eq!(safe_name("console.txt").as_deref(), Some("console.txt"));
        assert_eq!(safe_name("CONSOLE").as_deref(), Some("CONSOLE"));
        assert_eq!(safe_name("COM0.txt").as_deref(), Some("COM0.txt"));
        assert_eq!(safe_name("COM10.txt").as_deref(), Some("COM10.txt"));
    }

    #[test]
    fn safe_name_truncates_to_200_bytes_keeping_extension() {
        let long_ascii = format!("{}{}", "a".repeat(300), ".txt");
        let safe = safe_name(&long_ascii).unwrap();
        assert_eq!(safe.len(), 200);
        assert!(safe.ends_with(".txt"));

        let long_korean = format!("{}{}", "한".repeat(100), ".md");
        let safe = safe_name(&long_korean).unwrap();
        assert!(safe.len() <= 200);
        assert!(safe.ends_with(".md"));
        assert!(safe.starts_with('한'));

        let no_ext = "b".repeat(500);
        let safe = safe_name(&no_ext).unwrap();
        assert_eq!(safe.len(), 200);
    }

    #[test]
    fn duplicate_attachment_names_are_rejected() {
        let bundle = Bundle {
            note: String::new(),
            files: vec![
                ("dir/a.txt".to_string(), b"1".to_vec()),
                ("other/A.TXT".to_string(), b"2".to_vec()),
            ],
        };
        let packed = pack(&bundle).unwrap();
        let err = unpack(&packed).err().expect("unpack should fail");
        assert!(
            err.to_string().contains("duplicate attachment name"),
            "{err}"
        );
    }

    #[test]
    fn zip_bomb_exceeding_cap_is_rejected() {
        let data = vec![0u8; MAX_BYTES + 1];
        let packed = write_zip(&[("files/x.bin", &data)]);
        assert!(
            packed.len() < MAX_BYTES,
            "compressible bomb should stay small"
        );
        let err = unpack(&packed).err().expect("unpack should fail");
        assert!(err.to_string().contains("exceeds"), "{err}");
    }

    #[test]
    fn unknown_entry_is_rejected() {
        let packed = write_zip(&[("note.md", b"hi"), ("payload.exe", b"x")]);
        let err = unpack(&packed).err().expect("unpack should fail");
        assert!(err.to_string().contains("unknown entry"), "{err}");
    }

    #[test]
    fn missing_note_is_rejected() {
        let packed = write_zip(&[("files/a.txt", b"x")]);
        let err = unpack(&packed).err().expect("unpack should fail");
        assert!(err.to_string().contains("missing note.md"), "{err}");
    }

    #[test]
    fn note_must_be_utf8() {
        let packed = write_zip(&[("note.md", &[0xff, 0xfe, 0xfd])]);
        let err = unpack(&packed).err().expect("unpack should fail");
        assert!(err.to_string().contains("UTF-8"), "{err}");
    }

    #[test]
    fn pack_enforces_size_and_entry_caps() {
        let oversized = Bundle {
            note: "x".repeat(MAX_BYTES + 1),
            files: Vec::new(),
        };
        assert!(pack(&oversized).is_err());

        let too_many: Vec<(String, Vec<u8>)> = (0..MAX_ENTRIES)
            .map(|i| (format!("f{i}.txt"), Vec::new()))
            .collect();
        let bundle = Bundle {
            note: String::new(),
            files: too_many,
        };
        assert!(pack(&bundle).is_err());

        let at_limit: Vec<(String, Vec<u8>)> = (0..MAX_ENTRIES - 1)
            .map(|i| (format!("f{i}.txt"), Vec::new()))
            .collect();
        let bundle = Bundle {
            note: String::new(),
            files: at_limit,
        };
        assert!(pack(&bundle).is_ok());
    }
}
