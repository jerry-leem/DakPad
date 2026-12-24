//! 정음 메모패드 `.HMD`에서 본문 글자만 읽는다. 형식은 docs/hmd.md를 따른다.

use anyhow::{ensure, Context, Result};
use encoding_rs::Encoding;

const MAX_BYTES: usize = 10 * 1024 * 1024;

/// 본문이 아닌 그룹. `\*`로 시작하는 그룹도 버린다.
const SKIPPED: [&[u8]; 7] = [
    b"fonttbl",
    b"colortbl",
    b"stylesheet",
    b"info",
    b"pict",
    b"object",
    b"objdata",
];

pub fn text(bytes: &[u8]) -> Result<String> {
    ensure!(bytes.len() <= MAX_BYTES, "HMD file is too large");
    ensure!(bytes.starts_with(b"SAMSUNGMEMO_1.2"), "not an HMD file");
    let start = bytes
        .windows(5)
        .position(|w| w == b"{\\rtf")
        .context("HMD file has no RTF text")?;
    rtf(&bytes[start..])
}

struct Output {
    text: String,
    ansi: Vec<u8>,
    encoding: &'static Encoding,
}

impl Output {
    /// cp949 글자는 두 바이트이므로 이어진 바이트를 모아서 변환한다.
    fn flush(&mut self) {
        let (decoded, _) = self.encoding.decode_without_bom_handling(&self.ansi);
        self.text.push_str(&decoded);
        self.ansi.clear();
    }

    fn push(&mut self, c: char) {
        self.flush();
        self.text.push(c);
    }
}

#[derive(Clone, Copy)]
struct Group {
    skipped: bool,
    /// `\uN` 뒤에 붙는 대체 글자 수 (`\ucN`)
    fallback: usize,
}

fn codepage(number: i64) -> &'static Encoding {
    match number {
        932 => encoding_rs::SHIFT_JIS,
        936 => encoding_rs::GBK,
        950 => encoding_rs::BIG5,
        1252 => encoding_rs::WINDOWS_1252,
        _ => encoding_rs::EUC_KR,
    }
}

fn rtf(input: &[u8]) -> Result<String> {
    let mut out = Output {
        text: String::new(),
        ansi: Vec::new(),
        encoding: encoding_rs::EUC_KR,
    };
    let mut group = Group {
        skipped: false,
        fallback: 1,
    };
    let mut parents = Vec::new();
    let mut ignore = 0;
    let mut high = None;
    let mut i = 0;
    while i < input.len() {
        let byte = input[i];
        i += 1;
        // `\uN` 뒤의 대체 글자 한 개: 일반 바이트 또는 `\'xx`
        let mut literal = None;
        match byte {
            b'{' => {
                parents.push(group);
                ignore = 0;
            }
            b'}' => {
                group = parents.pop().context("unbalanced RTF")?;
                ignore = 0;
                if parents.is_empty() {
                    out.flush();
                    return Ok(out.text.trim_end().to_string());
                }
            }
            b'\r' | b'\n' | 0 => {}
            b'\\' => {
                let Some(&next) = input.get(i) else { break };
                if next.is_ascii_alphabetic() {
                    let from = i;
                    while input.get(i).is_some_and(u8::is_ascii_alphabetic) {
                        i += 1;
                    }
                    let word = &input[from..i];
                    let digits = i;
                    if input.get(i) == Some(&b'-') {
                        i += 1;
                    }
                    while input.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                    let number = std::str::from_utf8(&input[digits..i])
                        .ok()
                        .and_then(|s| s.parse::<i64>().ok());
                    if input.get(i) == Some(&b' ') {
                        i += 1;
                    }
                    if word == b"bin" {
                        let length = number.unwrap_or(0).max(0) as usize;
                        i = i.saturating_add(length).min(input.len());
                    } else if SKIPPED.contains(&word) {
                        group.skipped = true;
                    } else if !group.skipped {
                        match (word, number) {
                            (b"par" | b"line", _) => out.push('\n'),
                            (b"tab", _) => out.push('\t'),
                            (b"ansicpg", Some(n)) => out.encoding = codepage(n),
                            (b"uc", Some(n)) => group.fallback = n.clamp(0, 16) as usize,
                            (b"u", Some(n)) => {
                                // 16비트 부호 있는 값이며 BMP 밖 글자는 두 번에 나뉜다.
                                let unit = n as u16;
                                if (0xd800..0xdc00).contains(&unit) {
                                    high = Some(unit);
                                } else {
                                    let units = high.take().into_iter().chain([unit]);
                                    for c in char::decode_utf16(units) {
                                        out.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
                                    }
                                }
                                ignore = group.fallback;
                            }
                            _ => {}
                        }
                    }
                } else {
                    i += 1;
                    match next {
                        b'\'' => {
                            literal = input
                                .get(i..i + 2)
                                .and_then(|h| std::str::from_utf8(h).ok())
                                .and_then(|h| u8::from_str_radix(h, 16).ok());
                            i = (i + 2).min(input.len());
                        }
                        b'\\' | b'{' | b'}' => literal = Some(next),
                        b'*' => group.skipped = true,
                        b'~' => literal = Some(b' '),
                        b'\r' | b'\n' if !group.skipped => out.push('\n'),
                        _ => {}
                    }
                }
            }
            _ => literal = Some(byte),
        }
        if let Some(byte) = literal {
            if ignore > 0 {
                ignore -= 1;
            } else if !group.skipped {
                out.ansi.push(byte);
            }
        }
    }
    anyhow::bail!("truncated RTF")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rtf: &[u8]) -> Vec<u8> {
        let mut bytes = b"SAMSUNGMEMO_1.2\x1a".to_vec();
        bytes.resize(157, 0);
        bytes.extend_from_slice(rtf);
        bytes.extend_from_slice(b"\r\n\0");
        bytes
    }

    #[test]
    fn korean_ansi_unicode_and_skipped_groups() -> Result<()> {
        let source = br"{\rtf1\ansi\ansicpg949{\fonttbl{\f0 Gulim;}}{\*\generator x;}
{\pict\bin3 }}}0102}\f0 \'c7\'d1\'b1\'db\par\uc1\u44032?\tab\{a\}}";
        assert_eq!(text(&file(source))?, "한글\n가\t{a}");
        Ok(())
    }

    #[test]
    fn surrogate_pair() -> Result<()> {
        assert_eq!(text(&file(br"{\rtf1 \u-10179?\u-8704?}"))?, "😀");
        Ok(())
    }

    #[test]
    fn rejects_other_and_broken_files() {
        assert!(text(b"{\\rtf1 plain}").is_err());
        assert!(text(b"SAMSUNGMEMO_1.2 no text").is_err());
        assert!(text(&file(br"{\rtf1 cut{")).is_err());
        assert!(text(b"SAMSUNGMEMO_1.2{\\rtf1 \\").is_err());
        assert!(text(b"SAMSUNGMEMO_1.2{\\rtf1 \\'").is_err());
        assert!(text(b"SAMSUNGMEMO_1.2{\\rtf1 \\bin999999999999 ").is_err());
    }
}
