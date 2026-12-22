//! Bilddaten einer FITS-Datei.

use crate::{FitsError, Header};
use rayon::prelude::*;
use std::fs::File;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RowOrder {
    /// Erste gespeicherte Zeile ist unten. Standard bei FITS und Siril, auch wenn `ROWORDER` fehlt.
    BottomUp,
    /// Nur bei `ROWORDER = 'TOP-DOWN'`.
    TopDown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    /// 1 oder 3. `NAXIS3 = 1` zählt als 1, andere Werte sind `Unsupported`.
    pub channels: u32,
    /// 8, 16, 32, -32 oder -64.
    pub bitpix: i32,
    pub bzero: f64,
    pub bscale: f64,
    pub row_order: RowOrder,
}

impl Layout {
    pub fn from_header(header: &Header) -> Result<Layout, FitsError> {
        let bitpix_i64 = header.integer("BITPIX").ok_or(FitsError::InvalidKeyword("BITPIX"))?;
        let bitpix = i32::try_from(bitpix_i64).map_err(|_| FitsError::InvalidKeyword("BITPIX"))?;
        match bitpix {
            8 | 16 | 32 | -32 | -64 => {}
            64 => return Err(FitsError::Unsupported(format!("BITPIX = {bitpix}"))),
            _ => return Err(FitsError::InvalidKeyword("BITPIX")),
        }

        let naxis = header.integer("NAXIS").ok_or(FitsError::InvalidKeyword("NAXIS"))?;
        if naxis < 0 {
            return Err(FitsError::InvalidKeyword("NAXIS"));
        }
        if naxis != 2 && naxis != 3 {
            return Err(FitsError::Unsupported(format!("NAXIS = {naxis} (erwartet 2 oder 3)")));
        }

        let width_i64 = header.integer("NAXIS1").ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        if width_i64 <= 0 {
            return Err(FitsError::InvalidKeyword("NAXIS1"));
        }
        let width = u32::try_from(width_i64).map_err(|_| FitsError::InvalidKeyword("NAXIS1"))?;

        let height_i64 = header.integer("NAXIS2").ok_or(FitsError::InvalidKeyword("NAXIS2"))?;
        if height_i64 <= 0 {
            return Err(FitsError::InvalidKeyword("NAXIS2"));
        }
        let height = u32::try_from(height_i64).map_err(|_| FitsError::InvalidKeyword("NAXIS2"))?;

        let channels = if naxis == 2 {
            1
        } else {
            let naxis3 = header.integer("NAXIS3").ok_or(FitsError::InvalidKeyword("NAXIS3"))?;
            match naxis3 {
                1 => 1,
                3 => 3,
                ..=0 => return Err(FitsError::InvalidKeyword("NAXIS3")),
                other => {
                    return Err(FitsError::Unsupported(format!("NAXIS3 = {other} (erwartet 1 oder 3)")));
                }
            }
        };

        let pixels =
            u64::from(width).checked_mul(u64::from(height)).ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        usize::try_from(pixels).map_err(|_| FitsError::InvalidKeyword("NAXIS1"))?;
        let bytes_per_sample = u64::from(bitpix.unsigned_abs() / 8);
        let data_bytes = pixels
            .checked_mul(u64::from(channels))
            .and_then(|n| n.checked_mul(bytes_per_sample))
            .ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        if header.data_offset().checked_add(data_bytes).is_none() {
            return Err(FitsError::InvalidKeyword("NAXIS1"));
        }

        let bzero = match header.get("BZERO") {
            None => 0.0,
            Some(_) => header.float("BZERO").ok_or(FitsError::InvalidKeyword("BZERO"))?,
        };
        let bscale = match header.get("BSCALE") {
            None => 1.0,
            Some(_) => header.float("BSCALE").ok_or(FitsError::InvalidKeyword("BSCALE"))?,
        };
        let row_order = match header.text("ROWORDER") {
            Some(order) if order.eq_ignore_ascii_case("TOP-DOWN") => RowOrder::TopDown,
            _ => RowOrder::BottomUp,
        };

        Ok(Layout { width, height, channels, bitpix, bzero, bscale, row_order })
    }

    pub fn pixels_per_channel(&self) -> usize {
        self.width as usize * self.height as usize
    }

    pub(crate) fn bytes_per_sample(&self) -> usize {
        (self.bitpix.unsigned_abs() / 8) as usize
    }

    fn data_bytes_u64(&self) -> Option<u64> {
        u64::from(self.width)
            .checked_mul(u64::from(self.height))?
            .checked_mul(u64::from(self.channels))?
            .checked_mul(u64::from(self.bitpix.unsigned_abs() / 8))
    }
}

/// Kanäle hintereinander (R, dann G, dann B), Zeilen in Dateireihenfolge.
#[derive(Debug, Clone)]
pub struct Planar {
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub row_order: RowOrder,
    pub data: Vec<f32>,
}

impl Planar {
    pub fn channel(&self, index: u32) -> &[f32] {
        let n = self.width as usize * self.height as usize;
        &self.data[index as usize * n..(index as usize + 1) * n]
    }
}

/// Geöffnetes Bild. Die Pixel bleiben auf der Platte, bis sie gebraucht werden (Memory-Mapping).
pub struct FitsImage {
    header: Header,
    layout: Layout,
    map: memmap2::Mmap,
}

impl FitsImage {
    /// Prüft, ob die Datei lang genug ist (`Truncated`).
    pub fn open(path: &Path) -> Result<FitsImage, FitsError> {
        let mut file =
            File::open(path).map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?;
        let header = Header::read_from_file(&mut file, path)?;
        let layout = Layout::from_header(&header)?;

        let data_bytes = layout.data_bytes_u64().ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        let expected =
            header.data_offset().checked_add(data_bytes).ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        let file_len =
            file.metadata().map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?.len();
        if file_len < expected {
            return Err(FitsError::Truncated { expected, found: file_len });
        }
        if isize::try_from(expected).is_err() {
            return Err(FitsError::Unsupported(format!(
                "Datei ist zu groß für Memory-Mapping ({expected} Bytes)"
            )));
        }

        // Sicherheit: Die Datei wird nur lesend geöffnet und laut Projektregeln nicht verändert.
        // `no_probe_handle` erzwingt auf Windows ein rein lesendes Mapping ohne Schreib-Probe.
        let map = unsafe {
            memmap2::MmapOptions::new()
                .no_probe_handle()
                .map(&file)
                .map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?
        };
        if (map.len() as u64) < expected {
            return Err(FitsError::Truncated { expected, found: map.len() as u64 });
        }

        Ok(FitsImage { header, layout, map })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Ein Kanal als `f32`, parallel gelesen (rayon).
    ///
    /// Physikalischer Wert = gespeichert * BSCALE + BZERO. Ganzzahlbilder werden danach auf 0..1
    /// gebracht (8 Bit: / 255, 16 Bit: / 65535, 32 Bit: / 4294967295), Kommazahlen bleiben unverändert,
    /// auch wenn sie negativ oder größer als 1 sind. NaN bleibt NaN.
    pub fn channel(&self, index: u32) -> Result<Vec<f32>, FitsError> {
        let plane = self.channel_bytes(index)?;
        let format = SampleFormat::try_from_layout(&self.layout)?;
        let width = self.layout.width as usize;
        let row_bytes = width * self.layout.bytes_per_sample();

        let mut out = vec![0.0_f32; self.layout.pixels_per_channel()];
        out.par_chunks_exact_mut(width).zip(plane.par_chunks_exact(row_bytes)).for_each(
            |(dst_row, src_row)| {
                decode_row_to_f32(format, src_row, dst_row);
            },
        );
        Ok(out)
    }

    /// Wie [`FitsImage::channel`], aber direkt als Little-Endian-Bytes in einen vorhandenen Puffer
    /// (Länge = Pixel * 4). Für die Übergabe an die Grafikkarte.
    pub fn write_channel_le(&self, index: u32, out: &mut [u8]) -> Result<(), FitsError> {
        let expected_len = self
            .layout
            .pixels_per_channel()
            .checked_mul(4)
            .ok_or_else(|| FitsError::Unsupported("Puffergröße läuft über".into()))?;
        if out.len() != expected_len {
            return Err(FitsError::Unsupported(format!(
                "Ausgabepuffer hat {} Bytes, erwartet {expected_len}",
                out.len()
            )));
        }

        let plane = self.channel_bytes(index)?;
        let format = SampleFormat::try_from_layout(&self.layout)?;
        let width = self.layout.width as usize;
        let src_row_bytes = width * self.layout.bytes_per_sample();
        let dst_row_bytes = width * 4;

        out.par_chunks_exact_mut(dst_row_bytes).zip(plane.par_chunks_exact(src_row_bytes)).for_each(
            |(dst_row, src_row)| {
                decode_row_to_le_bytes(format, src_row, dst_row);
            },
        );
        Ok(())
    }

    /// Alle Kanäle, um einen ganzzahligen Faktor verkleinert (Mittelwert über factor x factor Pixel,
    /// NaN wird übersprungen, unvollständige Ränder fallen weg). Darf nicht das ganze Bild im Speicher halten.
    pub fn downsampled(&self, factor: u32) -> Result<Planar, FitsError> {
        if factor == 0 {
            return Err(FitsError::Unsupported("Verkleinerungsfaktor muss mindestens 1 sein".into()));
        }

        let out_w = self.layout.width / factor;
        let out_h = self.layout.height / factor;
        if out_w == 0 || out_h == 0 {
            return Err(FitsError::Unsupported(format!(
                "Verkleinerungsfaktor {factor} ist größer als das Bild ({}x{})",
                self.layout.width, self.layout.height
            )));
        }

        let format = SampleFormat::try_from_layout(&self.layout)?;
        let channels = self.layout.channels;
        let out_w_usize = out_w as usize;
        let out_h_usize = out_h as usize;
        let out_plane_len = out_w_usize * out_h_usize;
        let mut data = vec![0.0_f32; out_plane_len * channels as usize];

        let bps = self.layout.bytes_per_sample();
        let src_row_bytes = self.layout.width as usize * bps;
        let factor_usize = factor as usize;

        for ch in 0..channels {
            let plane = self.channel_bytes(ch)?;
            let out_plane = &mut data[ch as usize * out_plane_len..(ch as usize + 1) * out_plane_len];

            if factor == 1 {
                out_plane
                    .par_chunks_exact_mut(out_w_usize)
                    .zip(plane.par_chunks_exact(src_row_bytes))
                    .for_each(|(dst_row, src_row)| {
                        decode_row_to_f32(format, src_row, dst_row);
                    });
            } else {
                let row_used_bytes = out_w_usize * factor_usize * bps;
                out_plane.par_chunks_exact_mut(out_w_usize).enumerate().for_each_init(
                    || (vec![0.0_f64; out_w_usize], vec![0_u64; out_w_usize]),
                    |(sums, counts), (oy, out_row)| {
                        sums.fill(0.0);
                        counts.fill(0);

                        for dy in 0..factor_usize {
                            let row_start = (oy * factor_usize + dy) * src_row_bytes;
                            let src_row = &plane[row_start..row_start + row_used_bytes];
                            accumulate_row_blocks(format, src_row, factor_usize, sums, counts);
                        }

                        for ((dst, &sum), &cnt) in out_row.iter_mut().zip(sums.iter()).zip(counts.iter()) {
                            *dst = if cnt > 0 { (sum / cnt as f64) as f32 } else { f32::NAN };
                        }
                    },
                );
            }
        }

        Ok(Planar { width: out_w, height: out_h, channels, row_order: self.layout.row_order, data })
    }

    /// Gleichmäßige Stichprobe eines Kanals: jeder `step`-te Pixel in beiden Richtungen, `step` so gewählt, dass
    /// höchstens rund `max_samples` Werte entstehen. Anders als bei [`FitsImage::downsampled`] wird nicht gemittelt,
    /// deshalb bleibt die Streuung (Rauschen) erhalten. Siril rechnet seinen Autostretch aus allen Pixeln, eine
    /// solche Stichprobe trifft dieselben Werte.
    pub fn channel_sample(&self, index: u32, max_samples: usize) -> Result<Vec<f32>, FitsError> {
        let plane = self.channel_bytes(index)?;
        let format = SampleFormat::try_from_layout(&self.layout)?;
        let width = self.layout.width as usize;
        let height = self.layout.height as usize;
        let pixels = width as f64 * height as f64;
        let step = ((pixels / max_samples.max(1) as f64).sqrt().ceil() as usize).max(1);
        let row_bytes = width * self.layout.bytes_per_sample();
        let rows: Vec<usize> = (step / 2..height).step_by(step).collect();
        let picked: Vec<Vec<f32>> = rows
            .par_iter()
            .map_init(
                || vec![0.0_f32; width],
                |row, &y| {
                    decode_row_to_f32(format, &plane[y * row_bytes..(y + 1) * row_bytes], row);
                    row.iter().skip(step / 2).step_by(step).copied().collect()
                },
            )
            .collect();
        Ok(picked.concat())
    }

    /// Farbmuster, wenn es eine Rohaufnahme einer Farbkamera ist: ein Kanal und `BAYERPAT` gesetzt.
    pub fn bayer_pattern(&self) -> Option<BayerPattern> {
        if self.layout.channels != 1 {
            return None;
        }
        BayerPattern::parse(self.header.text("BAYERPAT")?)
    }

    /// Rohaufnahme einer Farbkamera: ein Kanal und `BAYERPAT` gesetzt (GRBG, RGGB, GBRG, BGGR).
    /// Liefert ein RGB-Bild halber Größe, je 2x2-Block ein Pixel (Grün = Mittelwert beider Grünpixel).
    /// `None`, wenn es keine solche Aufnahme ist. Das Muster gilt für die Zeilen in Dateireihenfolge.
    pub fn debayer_half(&self) -> Option<Result<Planar, FitsError>> {
        if self.layout.channels != 1 {
            return None;
        }
        let pattern = BayerPattern::parse(self.header.text("BAYERPAT")?)?;

        let out_w = self.layout.width / 2;
        let out_h = self.layout.height / 2;
        if out_w == 0 || out_h == 0 {
            return Some(Err(FitsError::Unsupported(format!(
                "Bild ist zu klein für 2x2-Debayering ({}x{})",
                self.layout.width, self.layout.height
            ))));
        }

        let plane = match self.channel_bytes(0) {
            Ok(p) => p,
            Err(err) => return Some(Err(err)),
        };
        let format = match SampleFormat::try_from_layout(&self.layout) {
            Ok(f) => f,
            Err(err) => return Some(Err(err)),
        };

        let src_w = self.layout.width as usize;
        let src_row_bytes = src_w * self.layout.bytes_per_sample();
        let out_w_usize = out_w as usize;
        let out_h_usize = out_h as usize;
        let plane_len = out_w_usize * out_h_usize;

        let mut data = vec![0.0_f32; plane_len * 3];
        let (r_plane, gb_planes) = data.split_at_mut(plane_len);
        let (g_plane, b_plane) = gb_planes.split_at_mut(plane_len);

        r_plane
            .par_chunks_exact_mut(out_w_usize)
            .zip(g_plane.par_chunks_exact_mut(out_w_usize))
            .zip(b_plane.par_chunks_exact_mut(out_w_usize))
            .enumerate()
            .for_each_init(
                || (vec![0.0_f32; src_w], vec![0.0_f32; src_w]),
                |(row0_buf, row1_buf), (oy, ((r_row, g_row), b_row))| {
                    let row0_start = (2 * oy) * src_row_bytes;
                    let row1_start = (2 * oy + 1) * src_row_bytes;
                    decode_row_to_f32(format, &plane[row0_start..row0_start + src_row_bytes], row0_buf);
                    decode_row_to_f32(format, &plane[row1_start..row1_start + src_row_bytes], row1_buf);

                    for (ox, ((r_dst, g_dst), b_dst)) in
                        r_row.iter_mut().zip(g_row.iter_mut()).zip(b_row.iter_mut()).enumerate()
                    {
                        let x0 = 2 * ox;
                        let tl = row0_buf[x0];
                        let tr = row0_buf[x0 + 1];
                        let bl = row1_buf[x0];
                        let br = row1_buf[x0 + 1];
                        let (r, g1, g2, b) = match pattern {
                            BayerPattern::Rggb => (tl, tr, bl, br),
                            BayerPattern::Grbg => (tr, tl, br, bl),
                            BayerPattern::Gbrg => (bl, tl, br, tr),
                            BayerPattern::Bggr => (br, tr, bl, tl),
                        };
                        *r_dst = r;
                        *g_dst = mean_pair(g1, g2);
                        *b_dst = b;
                    }
                },
            );

        Some(Ok(Planar { width: out_w, height: out_h, channels: 3, row_order: self.layout.row_order, data }))
    }

    pub(crate) fn channel_bytes(&self, index: u32) -> Result<&[u8], FitsError> {
        if index >= self.layout.channels {
            return Err(FitsError::Unsupported(format!(
                "Kanal {index} nicht vorhanden (Bild hat {} Kanäle)",
                self.layout.channels
            )));
        }
        let plane_bytes = self
            .layout
            .pixels_per_channel()
            .checked_mul(self.layout.bytes_per_sample())
            .ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        let offset =
            usize::try_from(self.header.data_offset()).map_err(|_| FitsError::InvalidKeyword("NAXIS1"))?;
        let start =
            offset.checked_add(index as usize * plane_bytes).ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        let end = start.checked_add(plane_bytes).ok_or(FitsError::InvalidKeyword("NAXIS1"))?;
        self.map
            .get(start..end)
            .ok_or(FitsError::Truncated { expected: end as u64, found: self.map.len() as u64 })
    }
}

/// Farbmuster einer Rohaufnahme (`BAYERPAT`), bezogen auf die Zeilen in Dateireihenfolge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BayerPattern {
    Rggb,
    Grbg,
    Gbrg,
    Bggr,
}

impl BayerPattern {
    /// Ob das Pixel in Spalte `x` und Zeile `y` (Dateireihenfolge, ab 0) grün ist.
    pub fn is_green(self, x: u32, y: u32) -> bool {
        let diagonal = (x + y).is_multiple_of(2);
        match self {
            Self::Grbg | Self::Gbrg => diagonal,
            Self::Rggb | Self::Bggr => !diagonal,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("RGGB") {
            Some(Self::Rggb)
        } else if trimmed.eq_ignore_ascii_case("GRBG") {
            Some(Self::Grbg)
        } else if trimmed.eq_ignore_ascii_case("GBRG") {
            Some(Self::Gbrg)
        } else if trimmed.eq_ignore_ascii_case("BGGR") {
            Some(Self::Bggr)
        } else {
            None
        }
    }
}

fn mean_pair(a: f32, b: f32) -> f32 {
    match (a.is_nan(), b.is_nan()) {
        (false, false) => ((f64::from(a) + f64::from(b)) * 0.5) as f32,
        (false, true) => a,
        (true, false) => b,
        (true, true) => f32::NAN,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum SampleFormat {
    F32BeIdentity,
    F32BeScaled { bscale: f64, bzero: f64 },
    F64BeIdentity,
    F64BeScaled { bscale: f64, bzero: f64 },
    U8Identity,
    U8Scaled { bscale: f64, bzero: f64 },
    I16UnsignedOffset,
    I16Scaled { bscale: f64, bzero: f64 },
    I32Scaled { bscale: f64, bzero: f64 },
}

impl SampleFormat {
    pub(crate) fn try_from_layout(layout: &Layout) -> Result<Self, FitsError> {
        let identity = layout.bscale == 1.0 && layout.bzero == 0.0;
        match layout.bitpix {
            -32 => Ok(if identity {
                Self::F32BeIdentity
            } else {
                Self::F32BeScaled { bscale: layout.bscale, bzero: layout.bzero }
            }),
            -64 => Ok(if identity {
                Self::F64BeIdentity
            } else {
                Self::F64BeScaled { bscale: layout.bscale, bzero: layout.bzero }
            }),
            8 => Ok(if identity {
                Self::U8Identity
            } else {
                Self::U8Scaled { bscale: layout.bscale, bzero: layout.bzero }
            }),
            16 => Ok(if layout.bscale == 1.0 && layout.bzero == 32768.0 {
                Self::I16UnsignedOffset
            } else {
                Self::I16Scaled { bscale: layout.bscale, bzero: layout.bzero }
            }),
            32 => Ok(Self::I32Scaled { bscale: layout.bscale, bzero: layout.bzero }),
            other => Err(FitsError::Unsupported(format!("BITPIX = {other}"))),
        }
    }
}

fn decode_row_to_f32(format: SampleFormat, src_row: &[u8], dst_row: &mut [f32]) {
    match format {
        SampleFormat::F32BeIdentity => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(4)) {
                *dst = f32::from_be_bytes([px[0], px[1], px[2], px[3]]);
            }
        }
        SampleFormat::F32BeScaled { bscale, bzero } => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(4)) {
                let raw = f32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                *dst = (f64::from(raw) * bscale + bzero) as f32;
            }
        }
        SampleFormat::F64BeIdentity => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(8)) {
                *dst = f64::from_be_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]) as f32;
            }
        }
        SampleFormat::F64BeScaled { bscale, bzero } => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(8)) {
                let raw = f64::from_be_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]);
                *dst = (raw * bscale + bzero) as f32;
            }
        }
        SampleFormat::U8Identity => {
            for (dst, &px) in dst_row.iter_mut().zip(src_row.iter()) {
                *dst = f32::from(px) / 255.0;
            }
        }
        SampleFormat::U8Scaled { bscale, bzero } => {
            for (dst, &px) in dst_row.iter_mut().zip(src_row.iter()) {
                *dst = ((f64::from(px) * bscale + bzero) / 255.0) as f32;
            }
        }
        SampleFormat::I16UnsignedOffset => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(2)) {
                // XOR mit 0x8000 entspricht i16 + 32768 ohne Überlauf.
                let unsigned = u16::from_be_bytes([px[0], px[1]]) ^ 0x8000;
                *dst = f32::from(unsigned) / 65535.0;
            }
        }
        SampleFormat::I16Scaled { bscale, bzero } => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(2)) {
                let raw = i16::from_be_bytes([px[0], px[1]]);
                *dst = ((f64::from(raw) * bscale + bzero) / 65535.0) as f32;
            }
        }
        SampleFormat::I32Scaled { bscale, bzero } => {
            for (dst, px) in dst_row.iter_mut().zip(src_row.chunks_exact(4)) {
                let raw = i32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                *dst = ((f64::from(raw) * bscale + bzero) / 4_294_967_295.0) as f32;
            }
        }
    }
}

pub(crate) fn decode_row_to_le_bytes(format: SampleFormat, src_row: &[u8], dst_row: &mut [u8]) {
    match format {
        SampleFormat::F32BeIdentity => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(4)) {
                let swapped = u32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                dst.copy_from_slice(&swapped.to_le_bytes());
            }
        }
        SampleFormat::F32BeScaled { bscale, bzero } => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(4)) {
                let raw = f32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                let val = (f64::from(raw) * bscale + bzero) as f32;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::F64BeIdentity => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(8)) {
                let val = f64::from_be_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]) as f32;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::F64BeScaled { bscale, bzero } => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(8)) {
                let raw = f64::from_be_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]);
                let val = (raw * bscale + bzero) as f32;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::U8Identity => {
            for (dst, &px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.iter()) {
                let val = f32::from(px) / 255.0;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::U8Scaled { bscale, bzero } => {
            for (dst, &px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.iter()) {
                let val = ((f64::from(px) * bscale + bzero) / 255.0) as f32;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::I16UnsignedOffset => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(2)) {
                let unsigned = u16::from_be_bytes([px[0], px[1]]) ^ 0x8000;
                let val = f32::from(unsigned) / 65535.0;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::I16Scaled { bscale, bzero } => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(2)) {
                let raw = i16::from_be_bytes([px[0], px[1]]);
                let val = ((f64::from(raw) * bscale + bzero) / 65535.0) as f32;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
        SampleFormat::I32Scaled { bscale, bzero } => {
            for (dst, px) in dst_row.as_chunks_mut::<4>().0.iter_mut().zip(src_row.chunks_exact(4)) {
                let raw = i32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                let val = ((f64::from(raw) * bscale + bzero) / 4_294_967_295.0) as f32;
                dst.copy_from_slice(&val.to_le_bytes());
            }
        }
    }
}

pub(crate) fn accumulate_row_blocks(
    format: SampleFormat,
    src_row: &[u8],
    factor: usize,
    sums: &mut [f64],
    counts: &mut [u64],
) {
    match format {
        SampleFormat::F32BeIdentity => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 4))
            {
                let mut s = 0.0_f64;
                let mut c = 0_u64;
                for px in block.as_chunks::<4>().0 {
                    let v = f32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                    if !v.is_nan() {
                        s += f64::from(v);
                        c += 1;
                    }
                }
                *sum += s;
                *count += c;
            }
        }
        SampleFormat::F32BeScaled { bscale, bzero } => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 4))
            {
                let mut s = 0.0_f64;
                let mut c = 0_u64;
                for px in block.as_chunks::<4>().0 {
                    let v = f32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                    if !v.is_nan() {
                        s += f64::from(v) * bscale + bzero;
                        c += 1;
                    }
                }
                *sum += s;
                *count += c;
            }
        }
        SampleFormat::F64BeIdentity => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 8))
            {
                let mut s = 0.0_f64;
                let mut c = 0_u64;
                for px in block.as_chunks::<8>().0 {
                    let v = f64::from_be_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]);
                    if !v.is_nan() {
                        s += v;
                        c += 1;
                    }
                }
                *sum += s;
                *count += c;
            }
        }
        SampleFormat::F64BeScaled { bscale, bzero } => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 8))
            {
                let mut s = 0.0_f64;
                let mut c = 0_u64;
                for px in block.as_chunks::<8>().0 {
                    let v = f64::from_be_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]);
                    if !v.is_nan() {
                        s += v * bscale + bzero;
                        c += 1;
                    }
                }
                *sum += s;
                *count += c;
            }
        }
        SampleFormat::U8Identity => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor))
            {
                let mut s = 0_u64;
                for &px in block {
                    s += u64::from(px);
                }
                *sum += s as f64 / 255.0;
                *count += factor as u64;
            }
        }
        SampleFormat::U8Scaled { bscale, bzero } => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor))
            {
                let mut s = 0.0_f64;
                for &px in block {
                    s += (f64::from(px) * bscale + bzero) / 255.0;
                }
                *sum += s;
                *count += factor as u64;
            }
        }
        SampleFormat::I16UnsignedOffset => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 2))
            {
                let mut s = 0_u64;
                for px in block.as_chunks::<2>().0 {
                    let unsigned = u16::from_be_bytes([px[0], px[1]]) ^ 0x8000;
                    s += u64::from(unsigned);
                }
                *sum += s as f64 / 65535.0;
                *count += factor as u64;
            }
        }
        SampleFormat::I16Scaled { bscale, bzero } => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 2))
            {
                let mut s = 0.0_f64;
                for px in block.as_chunks::<2>().0 {
                    let raw = i16::from_be_bytes([px[0], px[1]]);
                    s += (f64::from(raw) * bscale + bzero) / 65535.0;
                }
                *sum += s;
                *count += factor as u64;
            }
        }
        SampleFormat::I32Scaled { bscale, bzero } => {
            for ((sum, count), block) in
                sums.iter_mut().zip(counts.iter_mut()).zip(src_row.chunks_exact(factor * 4))
            {
                let mut s = 0.0_f64;
                for px in block.as_chunks::<4>().0 {
                    let raw = i32::from_be_bytes([px[0], px[1], px[2], px[3]]);
                    s += (f64::from(raw) * bscale + bzero) / 4_294_967_295.0;
                }
                *sum += s;
                *count += factor as u64;
            }
        }
    }
}
