//! Reads and rewrites text files without changing their encoding or line
//! endings, so an edited config looks untouched apart from the edit itself.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Not valid UTF-8 and no byte-order mark: an old Windows code page.
    Windows1252,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFile {
    /// The content with `\n` line endings.
    pub text: String,
    pub encoding: Encoding,
    pub crlf: bool,
}

impl TextFile {
    /// Returns `None` when the bytes look like a binary file.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (raw, encoding) = if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
            (String::from_utf8(rest.to_vec()).ok()?, Encoding::Utf8Bom)
        } else if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
            (utf16(rest, u16::from_le_bytes)?, Encoding::Utf16Le)
        } else if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
            (utf16(rest, u16::from_be_bytes)?, Encoding::Utf16Be)
        } else if bytes.iter().take(8192).any(|&b| b == 0) {
            return None;
        } else {
            match std::str::from_utf8(bytes) {
                Ok(text) => (text.to_owned(), Encoding::Utf8),
                Err(_) => {
                    let (text, _, bad) = encoding_rs::WINDOWS_1252.decode(bytes);
                    if bad {
                        return None;
                    }
                    (text.into_owned(), Encoding::Windows1252)
                }
            }
        };
        let crlf_count = raw.matches("\r\n").count();
        let lf_count = raw.matches('\n').count();
        // Mixed files keep their exact bytes: only normalise when every line
        // ending is CRLF.
        let crlf = crlf_count > 0 && crlf_count == lf_count;
        let text = if crlf { raw.replace("\r\n", "\n") } else { raw };
        Some(Self { text, encoding, crlf })
    }

    /// Encodes back to the original format. Fails when an old code page cannot
    /// hold a character in the new text.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let text = if self.crlf {
            self.text.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            self.text.clone()
        };
        Some(match self.encoding {
            Encoding::Utf8 => text.into_bytes(),
            Encoding::Utf8Bom => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
            Encoding::Utf16Le => {
                let mut out = vec![0xff, 0xfe];
                out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                out
            }
            Encoding::Utf16Be => {
                let mut out = vec![0xfe, 0xff];
                out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
                out
            }
            Encoding::Windows1252 => {
                let (bytes, _, bad) = encoding_rs::WINDOWS_1252.encode(&text);
                if bad {
                    return None;
                }
                bytes.into_owned()
            }
        })
    }
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|c| unit([c[0], c[1]])).collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_encoding_survives_a_round_trip() {
        let samples: [&[u8]; 6] = [
            b"plain\nlines\n",
            b"windows\r\nlines\r\n",
            b"mixed\r\nendings\nhere",
            &[0xef, 0xbb, 0xbf, b'h', b'i', b'\r', b'\n'],
            &[0xff, 0xfe, b'h', 0, b'i', 0, b'\r', 0, b'\n', 0],
            b"caf\xe9 old code page\r\n",
        ];
        for sample in samples {
            let file = TextFile::decode(sample).expect("text");
            assert_eq!(file.encode().unwrap(), sample, "{sample:?}");
        }
    }

    #[test]
    fn binary_is_not_text() {
        assert!(TextFile::decode(b"MZ\x90\0\x03\0\0").is_none());
    }

    #[test]
    fn a_character_the_code_page_cannot_hold_is_refused() {
        let mut file = TextFile::decode(b"caf\xe9").unwrap();
        file.text.push('日');
        assert!(file.encode().is_none());
    }
}
