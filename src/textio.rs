//! Text file encodings, line endings and char/byte index helpers.

use std::borrow::Cow;
use std::ops::Range;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// The system ANSI code page (e.g. Windows-1252).
    Ansi,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Ansi => "ANSI",
        }
    }
}

/// A decoded file: text with `\n` line endings plus what is needed to write it back unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub encoding: Encoding,
    pub crlf: bool,
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";
const UTF16LE_BOM: &[u8] = b"\xFF\xFE";
const UTF16BE_BOM: &[u8] = b"\xFE\xFF";

pub fn decode(bytes: &[u8]) -> Decoded {
    let (raw, encoding) = if let Some(rest) = bytes.strip_prefix(UTF8_BOM) {
        (String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom)
    } else if let Some(rest) = bytes.strip_prefix(UTF16LE_BOM) {
        (decode_utf16(rest, u16::from_le_bytes), Encoding::Utf16Le)
    } else if let Some(rest) = bytes.strip_prefix(UTF16BE_BOM) {
        (decode_utf16(rest, u16::from_be_bytes), Encoding::Utf16Be)
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) => (text.to_owned(), Encoding::Utf8),
            Err(_) => (ansi::decode(bytes), Encoding::Ansi),
        }
    };
    let crlf = raw.contains("\r\n");
    let text = if raw.contains('\r') {
        normalize_newlines(&raw)
    } else {
        raw
    };
    Decoded {
        text,
        encoding,
        crlf,
    }
}

fn decode_utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let units = bytes.chunks_exact(2).map(|pair| unit([pair[0], pair[1]]));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Convert `\r\n` and lone `\r` to `\n`.
pub fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn encode(text: &str, encoding: Encoding, crlf: bool) -> Vec<u8> {
    let text: Cow<'_, str> = if crlf {
        Cow::Owned(text.replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(text)
    };
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [UTF8_BOM, text.as_bytes()].concat(),
        Encoding::Utf16Le => UTF16LE_BOM
            .iter()
            .copied()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Encoding::Utf16Be => UTF16BE_BOM
            .iter()
            .copied()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
        Encoding::Ansi => ansi::encode(&text),
    }
}

/// Byte offset of the `char_index`-th character (clamped to the end of `text`).
pub fn byte_index(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Byte range for a character range (clamped and ordered).
pub fn byte_range(text: &str, chars: &Range<usize>) -> Range<usize> {
    let start = byte_index(text, chars.start);
    let end = byte_index(text, chars.end).max(start);
    start..end
}

pub fn char_slice<'a>(text: &'a str, chars: &Range<usize>) -> &'a str {
    &text[byte_range(text, chars)]
}

/// Character range of the first occurrence of `needle`.
pub fn find_chars(text: &str, needle: &str) -> Option<Range<usize>> {
    let byte = text.find(needle)?;
    let start = text[..byte].chars().count();
    Some(start..start + needle.chars().count())
}

mod ansi {
    use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar, WideCharToMultiByte};

    pub fn decode(bytes: &[u8]) -> String {
        let Ok(len) = i32::try_from(bytes.len()) else {
            return String::from_utf8_lossy(bytes).into_owned();
        };
        if len == 0 {
            return String::new();
        }
        // SAFETY: the input pointer/length describe `bytes`; a null output buffer queries the size.
        let needed = unsafe {
            MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0)
        };
        let Ok(capacity) = usize::try_from(needed) else {
            return String::from_utf8_lossy(bytes).into_owned();
        };
        if capacity == 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; capacity];
        // SAFETY: `wide` holds exactly `needed` UTF-16 units.
        let written = unsafe {
            MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), needed)
        };
        wide.truncate(usize::try_from(written).unwrap_or(0));
        String::from_utf16_lossy(&wide)
    }

    pub fn encode(text: &str) -> Vec<u8> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let Ok(len) = i32::try_from(wide.len()) else {
            return text.as_bytes().to_vec();
        };
        if len == 0 {
            return Vec::new();
        }
        // SAFETY: the input pointer/length describe `wide`; a null output buffer queries the size.
        let needed = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                0,
                wide.as_ptr(),
                len,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        let Ok(capacity) = usize::try_from(needed) else {
            return text.as_bytes().to_vec();
        };
        if capacity == 0 {
            return text.as_bytes().to_vec();
        }
        let mut out = vec![0u8; capacity];
        // SAFETY: `out` holds exactly `needed` bytes.
        let written = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                0,
                wide.as_ptr(),
                len,
                out.as_mut_ptr(),
                needed,
                std::ptr::null(),
                std::ptr::null_mut(),
            )
        };
        out.truncate(usize::try_from(written).unwrap_or(0));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_crlf_round_trips() {
        let decoded = decode(b"one\r\ntwo\r\n");
        assert_eq!(decoded.text, "one\ntwo\n");
        assert!(decoded.crlf);
        assert_eq!(decoded.encoding, Encoding::Utf8);
        assert_eq!(
            encode(&decoded.text, decoded.encoding, decoded.crlf),
            b"one\r\ntwo\r\n"
        );
    }

    #[test]
    fn boms_and_utf16_round_trip() {
        let decoded = decode(b"\xEF\xBB\xBFhi");
        assert_eq!(decoded.text, "hi");
        assert_eq!(decoded.encoding, Encoding::Utf8Bom);

        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
            let bytes = encode("héllo\nwörld", encoding, false);
            let decoded = decode(&bytes);
            assert_eq!(decoded.text, "héllo\nwörld");
            assert_eq!(decoded.encoding, encoding);
        }
    }

    #[test]
    fn lone_carriage_returns_become_newlines() {
        assert_eq!(decode(b"a\rb").text, "a\nb");
    }

    #[test]
    fn invalid_utf8_falls_back_to_ansi() {
        let decoded = decode(b"caf\xE9");
        assert_eq!(decoded.encoding, Encoding::Ansi);
        assert!(decoded.text.starts_with("caf"));
        assert_eq!(decoded.text.chars().count(), 4);
    }

    #[test]
    fn char_ranges_map_to_bytes() {
        let text = "aé€b";
        assert_eq!(byte_index(text, 2), 3);
        assert_eq!(char_slice(text, &(1..3)), "é€");
        assert_eq!(char_slice(text, &(2..99)), "€b");
        assert_eq!(find_chars(text, "€b"), Some(2..4));
    }
}
