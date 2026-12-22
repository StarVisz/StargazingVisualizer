//! Kopf und Zeilen einer FITS-Binärtabelle (`XTENSION = 'BINTABLE'`), Stück für Stück gelesen.

use crate::GalaxyError;
use std::borrow::Cow;

const BLOCK_SIZE: usize = 2880;
const CARD_SIZE: usize = 80;
const MAX_HEADER_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_CARDS: usize = MAX_HEADER_BYTES / CARD_SIZE;
const MAX_TFIELDS: usize = 10_000;
const MAX_ROW_WIDTH: usize = 16 * 1024 * 1024;
const SIMPLE_PREFIX: &[u8; 9] = b"SIMPLE  =";

/// Eine gelesene Zeile der Binärtabelle (alle Werte nach Typ-Umwandlung, aber noch ungefiltert).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedRow<'a> {
    pub name: Option<Cow<'a, str>>,
    pub ra: Option<f64>,
    pub dec: Option<f64>,
    pub kind: Option<Cow<'a, str>>,
    pub z: Option<f64>,
    pub z_unc: Option<f64>,
    pub z_spectroscopic: Option<bool>,
    pub distance_mpc: Option<f64>,
    pub diameter_arcsec: Option<f64>,
    pub axis_ratio: Option<f64>,
    pub position_angle: Option<f64>,
    pub mag_ks: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
enum CardValue {
    Logical(bool),
    Integer(i64),
    Real(f64),
    Text(String),
}

#[derive(Debug, Clone)]
struct Card {
    keyword: String,
    value: Option<CardValue>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ColumnKind {
    Logical,
    Byte,
    Int16,
    Int32,
    Int64,
    Ascii,
    Float32,
    Float64,
}

impl ColumnKind {
    fn elem_size(self) -> usize {
        match self {
            Self::Logical | Self::Byte | Self::Ascii => 1,
            Self::Int16 => 2,
            Self::Int32 | Self::Float32 => 4,
            Self::Int64 | Self::Float64 => 8,
        }
    }

    fn as_num_kind(self) -> Option<NumKind> {
        match self {
            Self::Byte => Some(NumKind::Byte),
            Self::Int16 => Some(NumKind::Int16),
            Self::Int32 => Some(NumKind::Int32),
            Self::Int64 => Some(NumKind::Int64),
            Self::Float32 => Some(NumKind::Float32),
            Self::Float64 => Some(NumKind::Float64),
            Self::Logical | Self::Ascii => None,
        }
    }

    fn is_integer(self) -> bool {
        matches!(self, Self::Byte | Self::Int16 | Self::Int32 | Self::Int64)
    }
}

#[derive(Debug, Clone, Copy)]
struct TextCol {
    offset: usize,
    len: usize,
}

impl TextCol {
    fn slice(self, row: &[u8]) -> &[u8] {
        row.get(self.offset..self.offset + self.len).unwrap_or(&[])
    }
}

#[derive(Debug, Clone, Copy)]
enum NumKind {
    Byte,
    Int16,
    Int32,
    Int64,
    Float32,
    Float64,
}

#[derive(Debug, Clone, Copy)]
struct NumCol {
    offset: usize,
    kind: NumKind,
    tnull: Option<i64>,
    tscal: f64,
    tzero: f64,
}

impl NumCol {
    fn read(self, row: &[u8]) -> Option<f64> {
        let raw = match self.kind {
            NumKind::Byte => {
                let value = i64::from(*row.get(self.offset)?);
                if self.tnull == Some(value) {
                    return None;
                }
                value as f64
            }
            NumKind::Int16 => {
                let bytes: [u8; 2] = row.get(self.offset..self.offset + 2)?.try_into().ok()?;
                let value = i64::from(i16::from_be_bytes(bytes));
                if self.tnull == Some(value) {
                    return None;
                }
                value as f64
            }
            NumKind::Int32 => {
                let bytes: [u8; 4] = row.get(self.offset..self.offset + 4)?.try_into().ok()?;
                let value = i64::from(i32::from_be_bytes(bytes));
                if self.tnull == Some(value) {
                    return None;
                }
                value as f64
            }
            NumKind::Int64 => {
                let bytes: [u8; 8] = row.get(self.offset..self.offset + 8)?.try_into().ok()?;
                let value = i64::from_be_bytes(bytes);
                if self.tnull == Some(value) {
                    return None;
                }
                value as f64
            }
            NumKind::Float32 => {
                let bytes: [u8; 4] = row.get(self.offset..self.offset + 4)?.try_into().ok()?;
                f64::from(f32::from_be_bytes(bytes))
            }
            NumKind::Float64 => {
                let bytes: [u8; 8] = row.get(self.offset..self.offset + 8)?.try_into().ok()?;
                f64::from_be_bytes(bytes)
            }
        };
        if !raw.is_finite() {
            return None;
        }
        let scaled = if self.tscal != 1.0 || self.tzero != 0.0 { raw * self.tscal + self.tzero } else { raw };
        scaled.is_finite().then_some(scaled)
    }
}

struct TableLayout {
    row_width: usize,
    expected_rows: u64,
    objname: TextCol,
    ra: NumCol,
    dec: NumCol,
    objtype: Option<TextCol>,
    z: Option<NumCol>,
    z_unc: Option<NumCol>,
    z_tech: Option<TextCol>,
    dist_mpc: Option<NumCol>,
    diam: Option<NumCol>,
    diam_ba: Option<NumCol>,
    diam_pa: Option<NumCol>,
    mag_ks: Option<NumCol>,
}

impl TableLayout {
    fn decode_row<'a>(&self, row: &'a [u8]) -> ParsedRow<'a> {
        ParsedRow {
            name: decode_fits_text(self.objname.slice(row)),
            ra: self.ra.read(row),
            dec: self.dec.read(row),
            kind: self.objtype.and_then(|col| decode_fits_text(col.slice(row))),
            z: self.z.and_then(|col| col.read(row)),
            z_unc: self.z_unc.and_then(|col| col.read(row)),
            z_spectroscopic: self.z_tech.and_then(|col| decode_z_spectroscopic(col.slice(row))),
            distance_mpc: self.dist_mpc.and_then(|col| col.read(row)),
            diameter_arcsec: self.diam.and_then(|col| col.read(row)),
            axis_ratio: self.diam_ba.and_then(|col| col.read(row)),
            position_angle: self.diam_pa.and_then(|col| col.read(row)),
            mag_ks: self.mag_ks.and_then(|col| col.read(row)),
        }
    }
}

enum Stage {
    PrimaryHeader { card_buf: [u8; CARD_SIZE], card_len: usize, cards_read: usize, cards: Vec<Card> },
    SkipPrimaryPad { remaining: usize },
    ExtensionHeader { card_buf: [u8; CARD_SIZE], card_len: usize, cards_read: usize, cards: Vec<Card> },
    SkipExtensionPad { remaining: usize },
    Rows { row_buf: Vec<u8> },
    Trailing,
}

/// Streaming-Parser für Primär-HDU (`NAXIS = 0`) gefolgt von einer `BINTABLE`-Erweiterung.
///
/// Hält im Datenbereich höchstens eine einzelne angefangene Zeile im Speicher.
pub(crate) struct FitsTableParser {
    stage: Stage,
    layout: Option<TableLayout>,
    rows_read: u64,
}

impl FitsTableParser {
    pub fn new() -> Self {
        Self {
            stage: Stage::PrimaryHeader {
                card_buf: [0; CARD_SIZE],
                card_len: 0,
                cards_read: 0,
                cards: Vec::new(),
            },
            layout: None,
            rows_read: 0,
        }
    }

    pub fn rows_read(&self) -> u64 {
        self.rows_read
    }

    pub fn progress(&self) -> (u64, Option<u64>) {
        (self.rows_read, self.layout.as_ref().map(|layout| layout.expected_rows))
    }

    /// Prüft am Ende des Datenstroms, ob alle laut `NAXIS2` angekündigten Zeilen gelesen wurden.
    pub fn finish_check(&self) -> Result<(), GalaxyError> {
        match &self.stage {
            Stage::Trailing => Ok(()),
            Stage::Rows { .. } => {
                let expected = self.layout.as_ref().map_or(0, |layout| layout.expected_rows);
                Err(GalaxyError::Incomplete { read: self.rows_read, expected })
            }
            Stage::SkipExtensionPad { .. } => {
                let expected = self.layout.as_ref().map_or(0, |layout| layout.expected_rows);
                if expected > 0 {
                    Err(GalaxyError::Incomplete { read: 0, expected })
                } else {
                    Err(GalaxyError::Invalid(
                        "Tabellenkopf unvollständig (Blockfüllung abgeschnitten)".into(),
                    ))
                }
            }
            Stage::PrimaryHeader { .. } | Stage::SkipPrimaryPad { .. } | Stage::ExtensionHeader { .. } => {
                Err(GalaxyError::Invalid("FITS-Datei enthält keine vollständige BINTABLE-Tabelle".into()))
            }
        }
    }

    /// Verarbeitet den nächsten Byteblock und ruft `on_row` für jede abgeschlossene Tabellenzeile auf.
    pub fn push(
        &mut self,
        mut input: &[u8],
        mut on_row: impl FnMut(&ParsedRow<'_>) -> Result<(), GalaxyError>,
    ) -> Result<(), GalaxyError> {
        while !input.is_empty() {
            match &mut self.stage {
                Stage::PrimaryHeader { card_buf, card_len, cards_read, cards } => {
                    let take = (CARD_SIZE - *card_len).min(input.len());
                    card_buf[*card_len..*card_len + take].copy_from_slice(&input[..take]);
                    *card_len += take;
                    input = &input[take..];

                    if *cards_read == 0
                        && *card_len >= SIMPLE_PREFIX.len()
                        && &card_buf[..SIMPLE_PREFIX.len()] != SIMPLE_PREFIX
                    {
                        return Err(GalaxyError::Invalid("Keine gültige FITS-Datei (SIMPLE fehlt)".into()));
                    }

                    if *card_len < CARD_SIZE {
                        break;
                    }

                    *card_len = 0;
                    *cards_read += 1;

                    if is_end_card(card_buf) {
                        validate_primary_header(cards)?;
                        let pad = block_padding(*cards_read * CARD_SIZE);
                        self.stage = if pad > 0 {
                            Stage::SkipPrimaryPad { remaining: pad }
                        } else {
                            Stage::ExtensionHeader {
                                card_buf: [0; CARD_SIZE],
                                card_len: 0,
                                cards_read: 0,
                                cards: Vec::new(),
                            }
                        };
                    } else {
                        if *cards_read >= MAX_HEADER_CARDS {
                            return Err(GalaxyError::Invalid("Primärkopf ohne END oder zu groß".into()));
                        }
                        push_card(cards, card_buf);
                    }
                }
                Stage::SkipPrimaryPad { remaining } => {
                    let take = (*remaining).min(input.len());
                    *remaining -= take;
                    input = &input[take..];
                    if *remaining == 0 {
                        self.stage = Stage::ExtensionHeader {
                            card_buf: [0; CARD_SIZE],
                            card_len: 0,
                            cards_read: 0,
                            cards: Vec::new(),
                        };
                    }
                }
                Stage::ExtensionHeader { card_buf, card_len, cards_read, cards } => {
                    let take = (CARD_SIZE - *card_len).min(input.len());
                    card_buf[*card_len..*card_len + take].copy_from_slice(&input[..take]);
                    *card_len += take;
                    input = &input[take..];

                    if *card_len < CARD_SIZE {
                        break;
                    }

                    *card_len = 0;
                    *cards_read += 1;

                    if is_end_card(card_buf) {
                        let layout = build_table_layout(cards)?;
                        let pad = block_padding(*cards_read * CARD_SIZE);
                        let row_width = layout.row_width;
                        let expected_rows = layout.expected_rows;
                        self.layout = Some(layout);
                        self.stage = if pad > 0 {
                            Stage::SkipExtensionPad { remaining: pad }
                        } else if expected_rows == 0 {
                            Stage::Trailing
                        } else {
                            Stage::Rows { row_buf: Vec::with_capacity(row_width) }
                        };
                    } else {
                        if *cards_read >= MAX_HEADER_CARDS {
                            return Err(GalaxyError::Invalid("Tabellenkopf ohne END oder zu groß".into()));
                        }
                        push_card(cards, card_buf);
                        if *cards_read == 1 {
                            validate_xtension_card(cards.first())?;
                        }
                    }
                }
                Stage::SkipExtensionPad { remaining } => {
                    let take = (*remaining).min(input.len());
                    *remaining -= take;
                    input = &input[take..];
                    if *remaining == 0 {
                        let Some(layout) = self.layout.as_ref() else {
                            return Err(GalaxyError::Invalid("Interner Zustand ohne Tabellenaufbau".into()));
                        };
                        self.stage = if layout.expected_rows == 0 {
                            Stage::Trailing
                        } else {
                            Stage::Rows { row_buf: Vec::with_capacity(layout.row_width) }
                        };
                    }
                }
                Stage::Rows { row_buf } => {
                    let Some(layout) = self.layout.as_ref() else {
                        return Err(GalaxyError::Invalid("Interner Zustand ohne Tabellenaufbau".into()));
                    };
                    let row_width = layout.row_width;
                    let expected_rows = layout.expected_rows;

                    if !row_buf.is_empty() {
                        let need = row_width - row_buf.len();
                        let take = need.min(input.len());
                        row_buf.extend_from_slice(&input[..take]);
                        input = &input[take..];

                        if row_buf.len() < row_width {
                            break;
                        }

                        let res = {
                            let parsed = layout.decode_row(row_buf);
                            self.rows_read += 1;
                            on_row(&parsed)
                        };
                        row_buf.clear();
                        res?;

                        if self.rows_read >= expected_rows {
                            self.stage = Stage::Trailing;
                            continue;
                        }
                    }

                    // Schneller Pfad ohne Kopie, solange ganze Zeilen im Eingabestück liegen.
                    while input.len() >= row_width && self.rows_read < expected_rows {
                        let (row_slice, rest) = input.split_at(row_width);
                        input = rest;
                        let parsed = layout.decode_row(row_slice);
                        self.rows_read += 1;
                        on_row(&parsed)?;
                    }

                    if self.rows_read >= expected_rows {
                        self.stage = Stage::Trailing;
                    } else if !input.is_empty() {
                        row_buf.extend_from_slice(input);
                        input = &[];
                    }
                }
                Stage::Trailing => {
                    break;
                }
            }
        }
        Ok(())
    }
}

fn block_padding(bytes: usize) -> usize {
    let rem = bytes % BLOCK_SIZE;
    if rem == 0 { 0 } else { BLOCK_SIZE - rem }
}

fn is_end_card(card: &[u8; CARD_SIZE]) -> bool {
    &card[..8] == b"END     " && card[8..].iter().all(|&b| b == b' ' || b == 0)
}

fn push_card(cards: &mut Vec<Card>, card_bytes: &[u8; CARD_SIZE]) {
    let keyword = latin1_to_string(&card_bytes[..8]).trim_end_matches(' ').to_owned();

    if keyword.eq_ignore_ascii_case("CONTINUE") && card_bytes[8] != b'=' {
        if let Some(cont_text) = parse_quoted_string(&card_bytes[8..])
            && let Some(prev) = cards.last_mut()
            && let Some(CardValue::Text(prev_text)) = prev.value.as_mut()
        {
            if prev_text.ends_with('&') {
                prev_text.pop();
            }
            prev_text.push_str(&cont_text);
            if !cont_text.ends_with('&') {
                let trimmed_len = prev_text.trim_end_matches(' ').len();
                prev_text.truncate(trimmed_len);
            }
            return;
        }
        cards.push(Card { keyword, value: None });
        return;
    }

    if keyword.is_empty()
        || keyword.eq_ignore_ascii_case("HISTORY")
        || keyword.eq_ignore_ascii_case("COMMENT")
    {
        return;
    }

    let value = if card_bytes[8] == b'=' { parse_card_value(&card_bytes[9..]) } else { None };
    cards.push(Card { keyword, value });
}

fn validate_primary_header(cards: &[Card]) -> Result<(), GalaxyError> {
    if find_logical(cards, "SIMPLE") != Some(true) {
        return Err(GalaxyError::Invalid("Primärkopf hat kein SIMPLE = T".into()));
    }
    let Some(bitpix) = find_integer(cards, "BITPIX") else {
        return Err(GalaxyError::Invalid("Primärkopf hat kein gültiges BITPIX".into()));
    };
    if !matches!(bitpix, 8 | 16 | 32 | 64 | -32 | -64) {
        return Err(GalaxyError::Invalid(format!("Ungültiges BITPIX im Primärkopf: {bitpix}")));
    }
    let Some(naxis) = find_integer(cards, "NAXIS") else {
        return Err(GalaxyError::Invalid("Primärkopf hat kein gültiges NAXIS".into()));
    };
    if naxis != 0 {
        return Err(GalaxyError::Invalid(format!(
            "Primär-HDU muss leer sein (NAXIS = 0), gefunden: {naxis}"
        )));
    }
    Ok(())
}

fn validate_xtension_card(first_card: Option<&Card>) -> Result<(), GalaxyError> {
    let Some(card) = first_card else {
        return Err(GalaxyError::Invalid("Erweiterungskopf ist leer".into()));
    };
    if !card.keyword.eq_ignore_ascii_case("XTENSION") {
        return Err(GalaxyError::Invalid("Erweiterungskopf beginnt nicht mit XTENSION".into()));
    }
    match card.value.as_ref() {
        Some(CardValue::Text(kind)) if kind.eq_ignore_ascii_case("BINTABLE") => Ok(()),
        _ => Err(GalaxyError::Invalid("Erste Erweiterung ist keine BINTABLE".into())),
    }
}

fn build_table_layout(cards: &[Card]) -> Result<TableLayout, GalaxyError> {
    validate_xtension_card(cards.first())?;

    if find_integer(cards, "BITPIX") != Some(8) {
        return Err(GalaxyError::Invalid("BINTABLE erfordert BITPIX = 8".into()));
    }
    if find_integer(cards, "NAXIS") != Some(2) {
        return Err(GalaxyError::Invalid("BINTABLE erfordert NAXIS = 2".into()));
    }

    let naxis1_raw =
        find_integer(cards, "NAXIS1").ok_or_else(|| GalaxyError::Invalid("BINTABLE: NAXIS1 fehlt".into()))?;
    let naxis1 = usize::try_from(naxis1_raw)
        .map_err(|_| GalaxyError::Invalid(format!("BINTABLE: ungültiges NAXIS1 ({naxis1_raw})")))?;
    if naxis1 > MAX_ROW_WIDTH {
        return Err(GalaxyError::Invalid(format!(
            "BINTABLE: Zeilenbreite NAXIS1 ({naxis1}) überschreitet Grenze"
        )));
    }

    let naxis2_raw =
        find_integer(cards, "NAXIS2").ok_or_else(|| GalaxyError::Invalid("BINTABLE: NAXIS2 fehlt".into()))?;
    let expected_rows = u64::try_from(naxis2_raw)
        .map_err(|_| GalaxyError::Invalid(format!("BINTABLE: ungültiges NAXIS2 ({naxis2_raw})")))?;

    if let Some(pcount_val) = find_value(cards, "PCOUNT")
        && value_as_integer(pcount_val) != Some(0)
    {
        return Err(GalaxyError::Invalid("BINTABLE: PCOUNT != 0 wird nicht unterstützt".into()));
    }
    if let Some(gcount_val) = find_value(cards, "GCOUNT")
        && value_as_integer(gcount_val) != Some(1)
    {
        return Err(GalaxyError::Invalid("BINTABLE: GCOUNT muss 1 sein".into()));
    }

    let tfields_raw = find_integer(cards, "TFIELDS")
        .ok_or_else(|| GalaxyError::Invalid("BINTABLE: TFIELDS fehlt".into()))?;
    let tfields = usize::try_from(tfields_raw)
        .map_err(|_| GalaxyError::Invalid(format!("BINTABLE: ungültiges TFIELDS ({tfields_raw})")))?;
    if tfields == 0 || tfields > MAX_TFIELDS {
        return Err(GalaxyError::Invalid(format!(
            "BINTABLE: TFIELDS ({tfields}) außerhalb des gültigen Bereichs"
        )));
    }

    let mut cols: Vec<RawColMeta<'_>> = vec![RawColMeta::default(); tfields];

    for card in cards {
        let key_upper = card.keyword.to_ascii_uppercase();
        if let Some(col_idx) = parse_col_index(&key_upper, "TFORM", tfields) {
            if cols[col_idx].tform.is_some() {
                return Err(GalaxyError::Invalid(format!("Doppeltes Schlüsselwort {}", card.keyword)));
            }
            let Some(CardValue::Text(text)) = card.value.as_ref() else {
                return Err(GalaxyError::Invalid(format!("{} hat keinen gültigen Textwert", card.keyword)));
            };
            cols[col_idx].tform = Some(text.as_str());
        } else if let Some(col_idx) = parse_col_index(&key_upper, "TTYPE", tfields) {
            let Some(CardValue::Text(text)) = card.value.as_ref() else {
                continue;
            };
            cols[col_idx].ttype = Some(text.trim());
        } else if let Some(col_idx) = parse_col_index(&key_upper, "TNULL", tfields) {
            let parsed = card.value.as_ref().and_then(value_as_integer).ok_or(());
            cols[col_idx].tnull = Some(parsed);
        } else if let Some(col_idx) = parse_col_index(&key_upper, "TSCAL", tfields) {
            let Some(val) = card.value.as_ref().and_then(value_as_finite_f64) else {
                return Err(GalaxyError::Invalid(format!("{} hat keine gültige Zahl", card.keyword)));
            };
            cols[col_idx].tscal = Some(val);
        } else if let Some(col_idx) = parse_col_index(&key_upper, "TZERO", tfields) {
            let Some(val) = card.value.as_ref().and_then(value_as_finite_f64) else {
                return Err(GalaxyError::Invalid(format!("{} hat keine gültige Zahl", card.keyword)));
            };
            cols[col_idx].tzero = Some(val);
        }
    }

    let mut offset: usize = 0;
    let mut objname: Option<TextCol> = None;
    let mut ra: Option<NumCol> = None;
    let mut dec: Option<NumCol> = None;
    let mut objtype: Option<TextCol> = None;
    let mut z: Option<NumCol> = None;
    let mut z_unc: Option<NumCol> = None;
    let mut z_tech: Option<TextCol> = None;
    let mut dist_mpc: Option<NumCol> = None;
    let mut diam: Option<NumCol> = None;
    let mut diam_ba: Option<NumCol> = None;
    let mut diam_pa: Option<NumCol> = None;
    let mut mag_ks: Option<NumCol> = None;

    for (col_idx, col) in cols.iter().enumerate() {
        let col_num = col_idx + 1;
        let form_str =
            col.tform.ok_or_else(|| GalaxyError::Invalid(format!("BINTABLE: TFORM{col_num} fehlt")))?;
        let (repeat, col_kind) = parse_tform(form_str)?;
        let byte_width = repeat.checked_mul(col_kind.elem_size()).ok_or_else(|| {
            GalaxyError::Invalid(format!("BINTABLE: Spaltenbreite bei TFORM{col_num} läuft über"))
        })?;
        let next_offset = offset
            .checked_add(byte_width)
            .ok_or_else(|| GalaxyError::Invalid("BINTABLE: Summe der Spaltenbreiten läuft über".into()))?;

        let tnull = if col_kind.is_integer() {
            match col.tnull {
                Some(Ok(v)) => Some(v),
                Some(Err(())) => {
                    return Err(GalaxyError::Invalid(format!("BINTABLE: ungültiges TNULL{col_num}")));
                }
                None => None,
            }
        } else {
            None
        };
        let num_meta = NumMeta { tnull, tscal: col.tscal.unwrap_or(1.0), tzero: col.tzero.unwrap_or(0.0) };

        if let Some(name) = col.ttype {
            if name.eq_ignore_ascii_case("objname") {
                assign_text_col(&mut objname, name, offset, repeat, col_kind)?;
            } else if name.eq_ignore_ascii_case("ra") {
                assign_num_col(&mut ra, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("dec") {
                assign_num_col(&mut dec, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("objtype") {
                assign_text_col(&mut objtype, name, offset, repeat, col_kind)?;
            } else if name.eq_ignore_ascii_case("z") {
                assign_num_col(&mut z, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("z_unc") {
                assign_num_col(&mut z_unc, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("z_tech") {
                assign_text_col(&mut z_tech, name, offset, repeat, col_kind)?;
            } else if name.eq_ignore_ascii_case("DistMpc") {
                assign_num_col(&mut dist_mpc, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("Diam") {
                assign_num_col(&mut diam, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("Diam_ba") {
                assign_num_col(&mut diam_ba, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("Diam_pa") {
                assign_num_col(&mut diam_pa, name, offset, repeat, col_kind, num_meta)?;
            } else if name.eq_ignore_ascii_case("m_Ks") {
                assign_num_col(&mut mag_ks, name, offset, repeat, col_kind, num_meta)?;
            }
        }

        offset = next_offset;
    }

    if naxis1 < offset {
        return Err(GalaxyError::Invalid(format!(
            "BINTABLE: NAXIS1 ({naxis1}) ist kleiner als die Summe der Spaltenbreiten ({offset})"
        )));
    }

    let objname = objname.ok_or_else(|| GalaxyError::Invalid("Pflichtspalte 'objname' fehlt".into()))?;
    let ra = ra.ok_or_else(|| GalaxyError::Invalid("Pflichtspalte 'ra' fehlt".into()))?;
    let dec = dec.ok_or_else(|| GalaxyError::Invalid("Pflichtspalte 'dec' fehlt".into()))?;

    Ok(TableLayout {
        row_width: naxis1,
        expected_rows,
        objname,
        ra,
        dec,
        objtype,
        z,
        z_unc,
        z_tech,
        dist_mpc,
        diam,
        diam_ba,
        diam_pa,
        mag_ks,
    })
}

fn assign_text_col(
    slot: &mut Option<TextCol>,
    name: &str,
    offset: usize,
    repeat: usize,
    col_kind: ColumnKind,
) -> Result<(), GalaxyError> {
    if slot.is_some() {
        return Err(GalaxyError::Invalid(format!("Spalte '{name}' kommt doppelt vor")));
    }
    if col_kind != ColumnKind::Ascii || repeat == 0 {
        return Err(GalaxyError::Invalid(format!("Spalte '{name}' erfordert Textformat nA (n >= 1)")));
    }
    *slot = Some(TextCol { offset, len: repeat });
    Ok(())
}

#[derive(Clone, Default)]
struct RawColMeta<'a> {
    tform: Option<&'a str>,
    ttype: Option<&'a str>,
    tnull: Option<Result<i64, ()>>,
    tscal: Option<f64>,
    tzero: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct NumMeta {
    tnull: Option<i64>,
    tscal: f64,
    tzero: f64,
}

fn assign_num_col(
    slot: &mut Option<NumCol>,
    name: &str,
    offset: usize,
    repeat: usize,
    col_kind: ColumnKind,
    meta: NumMeta,
) -> Result<(), GalaxyError> {
    if slot.is_some() {
        return Err(GalaxyError::Invalid(format!("Spalte '{name}' kommt doppelt vor")));
    }
    let Some(kind) = col_kind.as_num_kind() else {
        return Err(GalaxyError::Invalid(format!("Spalte '{name}' erfordert ein numerisches Format")));
    };
    if repeat != 1 {
        return Err(GalaxyError::Invalid(format!(
            "Spalte '{name}' erwartet genau einen Zahlenwert, nicht {repeat}"
        )));
    }
    *slot = Some(NumCol { offset, kind, tnull: meta.tnull, tscal: meta.tscal, tzero: meta.tzero });
    Ok(())
}

fn parse_col_index(keyword_upper: &str, prefix: &str, tfields: usize) -> Option<usize> {
    let suffix = keyword_upper.strip_prefix(prefix)?;
    if suffix.is_empty() || suffix.starts_with('0') || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let num = suffix.parse::<usize>().ok()?;
    (1..=tfields).contains(&num).then_some(num - 1)
}

/// Parst `TFORMn` (`[Wiederholung]Typ`). Unbekannte Typen (`P`, `Q`, `X`, `C`, `M`, …) liefern `Invalid`.
fn parse_tform(raw: &str) -> Result<(usize, ColumnKind), GalaxyError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(GalaxyError::Invalid("Leeres TFORM".into()));
    }
    let digit_end = s.bytes().take_while(u8::is_ascii_digit).count();
    let repeat = if digit_end == 0 {
        1
    } else {
        s[..digit_end]
            .parse::<usize>()
            .map_err(|_| GalaxyError::Invalid(format!("Ungültige Wiederholungszahl in TFORM: '{raw}'")))?
    };
    let rest = &s[digit_end..];
    if rest.len() != 1 {
        return Err(GalaxyError::Invalid(format!("Ungültiges TFORM-Format: '{raw}'")));
    }
    let kind = match rest.as_bytes()[0] {
        b'L' => ColumnKind::Logical,
        b'B' => ColumnKind::Byte,
        b'I' => ColumnKind::Int16,
        b'J' => ColumnKind::Int32,
        b'K' => ColumnKind::Int64,
        b'A' => ColumnKind::Ascii,
        b'E' => ColumnKind::Float32,
        b'D' => ColumnKind::Float64,
        _ => {
            return Err(GalaxyError::Invalid(format!("Nicht unterstütztes TFORM-Format: '{raw}'")));
        }
    };
    Ok((repeat, kind))
}

fn find_value<'a>(cards: &'a [Card], keyword: &str) -> Option<&'a CardValue> {
    cards
        .iter()
        .filter(|card| card.keyword.eq_ignore_ascii_case(keyword))
        .find_map(|card| card.value.as_ref())
}

fn find_logical(cards: &[Card], keyword: &str) -> Option<bool> {
    match find_value(cards, keyword)? {
        CardValue::Logical(b) => Some(*b),
        _ => None,
    }
}

fn find_integer(cards: &[Card], keyword: &str) -> Option<i64> {
    value_as_integer(find_value(cards, keyword)?)
}

fn value_as_integer(value: &CardValue) -> Option<i64> {
    match *value {
        CardValue::Integer(n) => Some(n),
        CardValue::Real(x)
            if x.is_finite() && x.fract() == 0.0 && x >= (i64::MIN as f64) && x < -(i64::MIN as f64) =>
        {
            Some(x as i64)
        }
        _ => None,
    }
}

fn value_as_finite_f64(value: &CardValue) -> Option<f64> {
    let x = match *value {
        CardValue::Integer(n) => n as f64,
        CardValue::Real(x) => x,
        _ => return None,
    };
    x.is_finite().then_some(x)
}

fn trim_fits_bytes(bytes: &[u8]) -> &[u8] {
    // In FITS-Binärtabellen beendet ein NUL-Byte die Zeichenkette; der Rest ist Füllung.
    let up_to_nul = match bytes.iter().position(|&b| b == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    };
    let start = up_to_nul.iter().position(|&b| !b.is_ascii_whitespace()).unwrap_or(up_to_nul.len());
    let end = up_to_nul[start..]
        .iter()
        .rposition(|&b| !b.is_ascii_whitespace())
        .map_or(start, |pos| start + pos + 1);
    &up_to_nul[start..end]
}

fn decode_fits_text(bytes: &[u8]) -> Option<Cow<'_, str>> {
    let trimmed = trim_fits_bytes(bytes);
    if trimmed.is_empty() {
        return None;
    }
    match std::str::from_utf8(trimmed) {
        Ok(text) => Some(Cow::Borrowed(text)),
        Err(_) => Some(Cow::Owned(latin1_to_string(trimmed))),
    }
}

fn decode_z_spectroscopic(bytes: &[u8]) -> Option<bool> {
    let trimmed = trim_fits_bytes(bytes);
    if trimmed.is_empty() { None } else { Some(trimmed.eq_ignore_ascii_case(b"SPEC")) }
}

fn latin1_to_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        out.push(b as char);
    }
    out
}

fn trim_ascii_spaces(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|&b| b != b' ').unwrap_or(bytes.len());
    let end = bytes[start..].iter().rposition(|&b| b != b' ').map_or(start, |pos| start + pos + 1);
    &bytes[start..end]
}

fn parse_quoted_string(bytes: &[u8]) -> Option<String> {
    let start = bytes.iter().position(|&b| b != b' ')?;
    if bytes[start] != b'\'' {
        return None;
    }
    let mut text = String::new();
    let mut i = start + 1;
    let mut closed = false;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if bytes.get(i + 1) == Some(&b'\'') {
                text.push('\'');
                i += 2;
            } else {
                closed = true;
                break;
            }
        } else {
            text.push(bytes[i] as char);
            i += 1;
        }
    }
    if !closed {
        return None;
    }
    let trimmed_len = text.trim_end_matches(' ').len();
    text.truncate(trimmed_len);
    Some(text)
}

fn parse_card_value(bytes: &[u8]) -> Option<CardValue> {
    let first_non_space = bytes.iter().position(|&b| b != b' ')?;
    let trimmed_start = &bytes[first_non_space..];
    if trimmed_start[0] == b'/' {
        return None;
    }
    if trimmed_start[0] == b'\'' {
        return parse_quoted_string(trimmed_start).map(CardValue::Text);
    }

    let val_bytes = match trimmed_start.iter().position(|&b| b == b'/') {
        Some(slash) => trim_ascii_spaces(&trimmed_start[..slash]),
        None => trim_ascii_spaces(trimmed_start),
    };
    if val_bytes.is_empty() {
        return None;
    }
    let val_str = std::str::from_utf8(val_bytes).ok()?;
    if val_str == "T" {
        return Some(CardValue::Logical(true));
    }
    if val_str == "F" {
        return Some(CardValue::Logical(false));
    }
    if let Ok(int_val) = val_str.parse::<i64>() {
        return Some(CardValue::Integer(int_val));
    }
    parse_fits_real(val_str).map(CardValue::Real)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn card(text: &str) -> [u8; CARD_SIZE] {
        let mut buf = [b' '; CARD_SIZE];
        let bytes = text.as_bytes();
        let len = bytes.len().min(CARD_SIZE);
        buf[..len].copy_from_slice(&bytes[..len]);
        buf
    }

    fn header_block(cards: &[&str]) -> Vec<u8> {
        let mut out = Vec::new();
        for c in cards {
            out.extend_from_slice(&card(c));
        }
        out.extend_from_slice(&card("END"));
        let pad = block_padding(out.len());
        out.resize(out.len() + pad, b' ');
        out
    }

    fn primary_hdu() -> Vec<u8> {
        header_block(&[
            "SIMPLE  =                    T",
            "BITPIX  =                    8",
            "NAXIS   =                    0",
            "EXTEND  =                    T",
        ])
    }

    #[test]
    fn parse_tform_accepts_supported_and_rejects_unsupported() {
        assert_eq!(parse_tform("30A").expect("30A"), (30, ColumnKind::Ascii));
        assert_eq!(parse_tform("A").expect("A"), (1, ColumnKind::Ascii));
        assert_eq!(parse_tform("D").expect("D"), (1, ColumnKind::Float64));
        assert_eq!(parse_tform("2E").expect("2E"), (2, ColumnKind::Float32));
        assert_eq!(parse_tform("L").expect("L"), (1, ColumnKind::Logical));
        assert_eq!(parse_tform("4B").expect("4B"), (4, ColumnKind::Byte));
        assert_eq!(parse_tform("I").expect("I"), (1, ColumnKind::Int16));
        assert_eq!(parse_tform("J").expect("J"), (1, ColumnKind::Int32));
        assert_eq!(parse_tform("K").expect("K"), (1, ColumnKind::Int64));
        assert_eq!(parse_tform("0E").expect("0E"), (0, ColumnKind::Float32));

        for bad in ["", "P", "1P", "1PE", "Q", "1QD", "8X", "C", "M", "30 A", "-2E", "123", "d"] {
            assert!(
                matches!(parse_tform(bad), Err(GalaxyError::Invalid(_))),
                "TFORM sollte fehlschlagen: {bad:?}"
            );
        }
    }

    #[test]
    fn rejects_non_fits_and_image_only_and_missing_end() {
        let mut p = FitsTableParser::new();
        assert!(matches!(p.push(b"NOTAFITSFILE", |_| Ok(())), Err(GalaxyError::Invalid(_))));

        // Primär-HDU mit NAXIS = 2 (Bild statt Tabelle).
        let img = header_block(&[
            "SIMPLE  =                    T",
            "BITPIX  =                   16",
            "NAXIS   =                    2",
            "NAXIS1  =                   10",
            "NAXIS2  =                   10",
        ]);
        let mut p = FitsTableParser::new();
        assert!(matches!(p.push(&img, |_| Ok(())), Err(GalaxyError::Invalid(_))));

        // Primär-HDU ohne Erweiterung -> finish_check meldet Invalid.
        let mut p = FitsTableParser::new();
        p.push(&primary_hdu(), |_| Ok(())).expect("Primär-HDU ok");
        assert!(matches!(p.finish_check(), Err(GalaxyError::Invalid(_))));

        // Kopf ohne END, größer als 4 MiB -> Invalid.
        let mut p = FitsTableParser::new();
        p.push(&card("SIMPLE  =                    T"), |_| Ok(())).expect("SIMPLE");
        let blank = vec![b' '; BLOCK_SIZE];
        let mut got_err = false;
        for _ in 0..2000 {
            if let Err(GalaxyError::Invalid(_)) = p.push(&blank, |_| Ok(())) {
                got_err = true;
                break;
            }
        }
        assert!(got_err, "fehlende END-Karte muss abgebrochen werden");
    }

    #[test]
    fn rejects_naxis1_too_small_and_bad_tform() {
        let mut data = primary_hdu();
        data.extend_from_slice(&header_block(&[
            "XTENSION= 'BINTABLE'",
            "BITPIX  =                    8",
            "NAXIS   =                    2",
            "NAXIS1  =                   10",
            "NAXIS2  =                    1",
            "PCOUNT  =                    0",
            "GCOUNT  =                    1",
            "TFIELDS =                    3",
            "TTYPE1  = 'objname '",
            "TFORM1  = '10A     '",
            "TTYPE2  = 'ra      '",
            "TFORM2  = 'D       '",
            "TTYPE3  = 'dec     '",
            "TFORM3  = 'D       '",
        ]));
        let mut p = FitsTableParser::new();
        assert!(matches!(p.push(&data, |_| Ok(())), Err(GalaxyError::Invalid(_))));

        let mut bad_form = primary_hdu();
        bad_form.extend_from_slice(&header_block(&[
            "XTENSION= 'BINTABLE'",
            "BITPIX  =                    8",
            "NAXIS   =                    2",
            "NAXIS1  =                   34",
            "NAXIS2  =                    1",
            "PCOUNT  =                    0",
            "GCOUNT  =                    1",
            "TFIELDS =                    4",
            "TTYPE1  = 'objname '",
            "TFORM1  = '10A     '",
            "TTYPE2  = 'ra      '",
            "TFORM2  = 'D       '",
            "TTYPE3  = 'dec     '",
            "TFORM3  = 'D       '",
            "TTYPE4  = 'heap    '",
            "TFORM4  = '1PE     '",
        ]));
        let mut p = FitsTableParser::new();
        assert!(matches!(p.push(&bad_form, |_| Ok(())), Err(GalaxyError::Invalid(_))));
    }

    #[test]
    fn decodes_integer_columns_with_tnull_and_tscal() {
        let mut data = primary_hdu();
        data.extend_from_slice(&header_block(&[
            "XTENSION= 'BINTABLE'",
            "BITPIX  =                    8",
            "NAXIS   =                    2",
            "NAXIS1  =                   28",
            "NAXIS2  =                    2",
            "PCOUNT  =                    0",
            "GCOUNT  =                    1",
            "TFIELDS =                    7",
            "TTYPE1  = 'objname '",
            "TFORM1  = '8A      '",
            "TTYPE2  = 'ra      '",
            "TFORM2  = 'B       '",
            "TNULL2  =                  255",
            "TTYPE3  = 'dec     '",
            "TFORM3  = 'I       '",
            "TNULL3  =               -32768",
            "TTYPE4  = 'z       '",
            "TFORM4  = 'J       '",
            "TNULL4  =          -2147483648",
            "TSCAL4  =                1.D-4",
            "TTYPE5  = 'DistMpc '",
            "TFORM5  = 'K       '",
            "TNULL5  =                -9999",
            "TTYPE6  = 'z_tech  '",
            "TFORM6  = '4A      '",
            "TTYPE7  = 'skip    '",
            "TFORM7  = 'L       '",
        ]));
        // Zeile 1: alle gültig
        data.extend_from_slice(b"M 110   ");
        data.push(10u8);
        data.extend_from_slice(&41i16.to_be_bytes());
        data.extend_from_slice(&729i32.to_be_bytes());
        data.extend_from_slice(&350i64.to_be_bytes());
        data.extend_from_slice(b"SPEC");
        data.push(b'T');
        // Zeile 2: alle Ganzzahlen auf TNULL
        data.extend_from_slice(b"NULLOBJ\0");
        data.push(255u8);
        data.extend_from_slice(&i16::MIN.to_be_bytes());
        data.extend_from_slice(&i32::MIN.to_be_bytes());
        data.extend_from_slice(&(-9999i64).to_be_bytes());
        data.extend_from_slice(b"\0\0\0\0");
        data.push(0u8);

        let mut parser = FitsTableParser::new();
        let mut seen = Vec::new();
        for byte in data {
            parser
                .push(&[byte], |row| {
                    seen.push((
                        row.name.as_deref().map(str::to_owned),
                        row.ra,
                        row.dec,
                        row.z,
                        row.distance_mpc,
                        row.z_spectroscopic,
                    ));
                    Ok(())
                })
                .expect("push");
        }
        parser.finish_check().expect("vollständig");
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].0.as_deref(), Some("M 110"));
        assert_eq!(seen[0].1, Some(10.0));
        assert_eq!(seen[0].2, Some(41.0));
        assert!((seen[0].3.expect("z") - 0.0729).abs() < 1e-12);
        assert_eq!(seen[0].4, Some(350.0));
        assert_eq!(seen[0].5, Some(true));

        assert_eq!(seen[1].0.as_deref(), Some("NULLOBJ"));
        assert_eq!(seen[1].1, None);
        assert_eq!(seen[1].2, None);
        assert_eq!(seen[1].3, None);
        assert_eq!(seen[1].4, None);
        assert_eq!(seen[1].5, None);
    }
}
