//! Kopf einer FITS-Datei.

use crate::FitsError;
use std::fs::File;
use std::io::Read;
use std::path::Path;

const BLOCK_SIZE: usize = 2880;
const CARD_SIZE: usize = 80;
const INITIAL_READ: usize = 2 * BLOCK_SIZE;
const MAX_HEADER_BYTES: usize = 4 * 1024 * 1024;
const SIMPLE_PREFIX: &[u8; 9] = b"SIMPLE  =";

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Logical(bool),
    Integer(i64),
    Real(f64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Schlüsselwort ohne Leerzeichen am Ende, z. B. `NAXIS1`, `HISTORY`.
    pub keyword: String,
    /// `None` bei HISTORY, COMMENT, leeren Karten und undefinierten Werten.
    pub value: Option<Value>,
    /// Kommentar hinter `/`. Bei HISTORY und COMMENT der rohe Text ab Spalte 9 (bis 72 Zeichen,
    /// ohne Kürzung am Ende, weil [`Header::history`] daran Fortsetzungen erkennt).
    pub comment: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    cards: Vec<Card>,
    data_offset: u64,
}

impl Header {
    /// Liest nur so viele 2880-Byte-Blöcke, wie der Kopf lang ist (Abbruch mit `MissingEnd` nach 4 MiB).
    /// Muss auch für zehntausende Dateien nacheinander schnell sein: eine Datei öffnen, zuerst
    /// 5760 Bytes lesen, nur bei Bedarf weiterlesen.
    pub fn read_from_path(path: &Path) -> Result<Header, FitsError> {
        let mut file =
            File::open(path).map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?;
        Self::read_from_file(&mut file, path)
    }

    pub(crate) fn read_from_file(file: &mut File, path: &Path) -> Result<Header, FitsError> {
        let mut buf = vec![0u8; INITIAL_READ];
        let mut filled = 0usize;
        let mut scanned_cards = 0usize;

        loop {
            if filled == buf.len() {
                if buf.len() >= MAX_HEADER_BYTES {
                    return Err(FitsError::MissingEnd);
                }
                let next_len = (buf.len() + BLOCK_SIZE).min(MAX_HEADER_BYTES);
                buf.resize(next_len, 0);
            }

            let read_bytes = match file.read(&mut buf[filled..]) {
                Ok(n) => n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(source) => {
                    return Err(FitsError::Io { path: path.to_path_buf(), source });
                }
            };
            filled += read_bytes;

            if filled >= SIMPLE_PREFIX.len() && &buf[..SIMPLE_PREFIX.len()] != SIMPLE_PREFIX {
                return Err(FitsError::NotFits);
            }

            let complete_cards = filled / CARD_SIZE;
            while scanned_cards < complete_cards {
                let start = scanned_cards * CARD_SIZE;
                if is_end_card(&buf[start..start + CARD_SIZE]) {
                    return Self::parse(&buf[..filled]);
                }
                scanned_cards += 1;
            }

            if read_bytes == 0 {
                if filled < SIMPLE_PREFIX.len() || &buf[..SIMPLE_PREFIX.len()] != SIMPLE_PREFIX {
                    return Err(FitsError::NotFits);
                }
                return Err(FitsError::MissingEnd);
            }
        }
    }

    /// `bytes` beginnt beim ersten Byte der Datei und darf hinter dem Kopf beliebig weitergehen.
    /// Zeichen werden als Latin-1 gedeutet. Texte: Hochkommas entfernen, `''` zu `'`, Leerzeichen am
    /// Ende entfernen. Zahlen dürfen `D` als Exponent haben. `CONTINUE`-Karten hängen an den Text davor an.
    pub fn parse(bytes: &[u8]) -> Result<Header, FitsError> {
        if bytes.len() < SIMPLE_PREFIX.len() || &bytes[..SIMPLE_PREFIX.len()] != SIMPLE_PREFIX {
            return Err(FitsError::NotFits);
        }
        if bytes.len() < CARD_SIZE {
            return Err(FitsError::MissingEnd);
        }

        let scan_len = bytes.len().min(MAX_HEADER_BYTES);
        let mut cards: Vec<Card> = Vec::new();
        let mut end_card_index = None;

        for (card_idx, card_bytes) in bytes[..scan_len].as_chunks::<CARD_SIZE>().0.iter().enumerate() {
            if is_end_card(card_bytes) {
                end_card_index = Some(card_idx);
                break;
            }

            let keyword = latin1_to_string(&card_bytes[..8]).trim_end_matches(' ').to_string();

            if keyword.eq_ignore_ascii_case("CONTINUE") && card_bytes[8] != b'=' {
                if let Some((cont_text, _)) = parse_quoted_string(&card_bytes[8..])
                    && let Some(prev) = cards.last_mut()
                    && let Some(Value::Text(prev_text)) = prev.value.as_mut()
                {
                    if prev_text.ends_with('&') {
                        prev_text.pop();
                    }
                    prev_text.push_str(&cont_text);
                    // Nach dem letzten Glied einer CONTINUE-Kette Leerzeichen am Ende entfernen.
                    if !cont_text.ends_with('&') {
                        let trimmed_len = prev_text.trim_end_matches(' ').len();
                        prev_text.truncate(trimmed_len);
                    }
                    continue;
                }
                cards.push(Card {
                    keyword,
                    value: None,
                    comment: latin1_to_string(&card_bytes[8..]).trim().to_string(),
                });
                continue;
            }

            if keyword.is_empty() {
                cards.push(Card { keyword, value: None, comment: String::new() });
                continue;
            }

            if keyword.eq_ignore_ascii_case("HISTORY") || keyword.eq_ignore_ascii_case("COMMENT") {
                cards.push(Card { keyword, value: None, comment: latin1_to_string(&card_bytes[8..]) });
                continue;
            }

            if card_bytes[8] == b'=' {
                let (value, comment) = parse_value_and_comment(&card_bytes[9..]);
                cards.push(Card { keyword, value, comment });
            } else {
                cards.push(Card {
                    keyword,
                    value: None,
                    comment: latin1_to_string(&card_bytes[8..]).trim().to_string(),
                });
            }
        }

        let Some(end_idx) = end_card_index else {
            return Err(FitsError::MissingEnd);
        };

        let header_bytes = (end_idx + 1) * CARD_SIZE;
        let blocks = header_bytes.div_ceil(BLOCK_SIZE);
        let data_offset = (blocks * BLOCK_SIZE) as u64;

        Ok(Header { cards, data_offset })
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    /// Position des ersten Datenbytes (Vielfaches von 2880).
    pub fn data_offset(&self) -> u64 {
        self.data_offset
    }

    /// Erster Wert zu einem Schlüsselwort, Groß-/Kleinschreibung egal.
    pub fn get(&self, keyword: &str) -> Option<&Value> {
        self.cards.iter().filter(|c| c.keyword.eq_ignore_ascii_case(keyword)).find_map(|c| c.value.as_ref())
    }

    /// Text ohne Leerzeichen am Rand. Leere Texte ergeben `None`.
    pub fn text(&self, keyword: &str) -> Option<&str> {
        match self.get(keyword)? {
            Value::Text(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() { None } else { Some(trimmed) }
            }
            _ => None,
        }
    }

    /// Ganzzahl oder Kommazahl als `f64`. Nicht endliche Werte ergeben `None`.
    pub fn float(&self, keyword: &str) -> Option<f64> {
        let value = match *self.get(keyword)? {
            Value::Integer(n) => n as f64,
            Value::Real(x) => x,
            _ => return None,
        };
        value.is_finite().then_some(value)
    }

    /// Ganzzahl. Eine Kommazahl ohne Nachkommaanteil (z. B. `20.`) zählt auch.
    pub fn integer(&self, keyword: &str) -> Option<i64> {
        match *self.get(keyword)? {
            Value::Integer(n) => Some(n),
            Value::Real(x)
                if x.is_finite() && x.fract() == 0.0 && x >= (i64::MIN as f64) && x < -(i64::MIN as f64) =>
            {
                Some(x as i64)
            }
            _ => None,
        }
    }

    pub fn logical(&self, keyword: &str) -> Option<bool> {
        match *self.get(keyword)? {
            Value::Logical(b) => Some(b),
            _ => None,
        }
    }

    /// HISTORY-Einträge in Dateireihenfolge. Siril bricht lange Einträge nach 72 Zeichen hart um:
    /// Ist eine Karte voll (72 Zeichen, letztes kein Leerzeichen), gehört die nächste noch dazu.
    pub fn history(&self) -> Vec<String> {
        let mut entries = Vec::new();
        let mut current: Option<String> = None;

        for card in &self.cards {
            if !card.keyword.eq_ignore_ascii_case("HISTORY") {
                if let Some(entry) = current.take() {
                    entries.push(entry);
                }
                continue;
            }

            let raw = &card.comment;
            let is_full = raw.chars().count() == 72 && !raw.ends_with(' ');
            if let Some(mut entry) = current.take() {
                if is_full {
                    entry.push_str(raw);
                    current = Some(entry);
                } else {
                    entry.push_str(raw.trim_end_matches(' '));
                    entries.push(entry);
                }
            } else if is_full {
                current = Some(raw.clone());
            } else {
                entries.push(raw.trim_end_matches(' ').to_string());
            }
        }

        if let Some(entry) = current {
            entries.push(entry);
        }
        entries
    }
}

fn is_end_card(card: &[u8]) -> bool {
    card.len() == CARD_SIZE && &card[..8] == b"END     " && card[8..].iter().all(|&b| b == b' ' || b == 0)
}

fn latin1_to_string(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for &b in bytes {
        s.push(b as char);
    }
    s
}

fn trim_ascii_spaces(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|&b| b != b' ').unwrap_or(bytes.len());
    let end = bytes[start..].iter().rposition(|&b| b != b' ').map_or(start, |pos| start + pos + 1);
    &bytes[start..end]
}

fn parse_quoted_string(bytes: &[u8]) -> Option<(String, String)> {
    let start = bytes.iter().position(|&b| b != b' ')?;
    if bytes[start] != b'\'' {
        return None;
    }

    let mut text = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if bytes.get(i + 1) == Some(&b'\'') {
                text.push('\'');
                i += 2;
            } else {
                i += 1;
                break;
            }
        } else {
            text.push(bytes[i] as char);
            i += 1;
        }
    }

    let trimmed_len = text.trim_end_matches(' ').len();
    text.truncate(trimmed_len);

    let rest = &bytes[i..];
    let comment = match rest.iter().position(|&b| b == b'/') {
        Some(slash) => latin1_to_string(&rest[slash + 1..]).trim().to_string(),
        None => String::new(),
    };
    Some((text, comment))
}

fn parse_value_and_comment(bytes: &[u8]) -> (Option<Value>, String) {
    let Some(first_non_space) = bytes.iter().position(|&b| b != b' ') else {
        return (None, String::new());
    };

    let trimmed_start = &bytes[first_non_space..];
    if trimmed_start[0] == b'/' {
        let comment = latin1_to_string(&trimmed_start[1..]).trim().to_string();
        return (None, comment);
    }

    if trimmed_start[0] == b'\''
        && let Some((text, comment)) = parse_quoted_string(trimmed_start)
    {
        return (Some(Value::Text(text)), comment);
    }

    let (val_bytes, comment) = match trimmed_start.iter().position(|&b| b == b'/') {
        Some(slash) => (
            trim_ascii_spaces(&trimmed_start[..slash]),
            latin1_to_string(&trimmed_start[slash + 1..]).trim().to_string(),
        ),
        None => (trim_ascii_spaces(trimmed_start), String::new()),
    };

    if val_bytes.is_empty() {
        return (None, comment);
    }

    let Ok(val_str) = std::str::from_utf8(val_bytes) else {
        return (None, comment);
    };

    if val_str == "T" {
        return (Some(Value::Logical(true)), comment);
    }
    if val_str == "F" {
        return (Some(Value::Logical(false)), comment);
    }
    if let Ok(int_val) = val_str.parse::<i64>() {
        return (Some(Value::Integer(int_val)), comment);
    }
    if let Some(real_val) = parse_fits_real(val_str) {
        return (Some(Value::Real(real_val)), comment);
    }

    (None, comment)
}

fn parse_fits_real(s: &str) -> Option<f64> {
    let first = *s.as_bytes().first()?;
    if !(first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.')) {
        return None;
    }
    if !s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E' | b'd' | b'D')) {
        return None;
    }
    if s.contains(['D', 'd']) {
        s.replace(['D', 'd'], "e").parse::<f64>().ok()
    } else {
        s.parse::<f64>().ok()
    }
}
