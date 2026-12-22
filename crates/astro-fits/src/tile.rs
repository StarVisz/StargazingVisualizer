//! Kacheln in mehreren Verkleinerungsstufen für den Viewer.
//!
//! Stufe `n` verkleinert um den Faktor `f = 2^n`. Eine Kachel hat höchstens [`TILE_SIZE`] × [`TILE_SIZE`] Pixel.
//! Kacheln zählen wie am Bildschirm: Kachel (0, 0) liegt oben links, und die Zeilen innerhalb einer Kachel
//! laufen von oben nach unten, unabhängig von `ROWORDER`. Der Viewer muss die Zeilenreihenfolge der Datei
//! also nicht kennen.

use crate::image::{SampleFormat, accumulate_row_blocks, decode_row_to_le_bytes};
use crate::{FitsError, FitsImage, RowOrder};
use rayon::prelude::*;

/// Kantenlänge einer vollen Kachel in Pixeln der jeweiligen Stufe.
pub const TILE_SIZE: u32 = 1024;
/// Höchste erlaubte Stufe (Faktor 32.768).
pub const MAX_LEVEL: u32 = 15;

/// Maße einer gelieferten Kachel. Randkacheln sind kleiner als [`TILE_SIZE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileInfo {
    pub width: u32,
    pub height: u32,
    /// 1 oder 3, wie im Bild.
    pub channels: u32,
}

/// Maße eines `width` × `height` großen Bildes in Stufe `level`: `ceil(width / f)` × `ceil(height / f)`.
///
/// Pixel `(i, j)` der Stufe fasst die Bildschirmspalten `i*f .. min((i+1)*f, width)` und die Bildschirmzeilen
/// `j*f .. min((j+1)*f, height)` zusammen, am rechten und unteren Rand also weniger als `f` × `f` Pixel.
/// Kein Überlauf, auch nicht bei `level = MAX_LEVEL` und `u32::MAX`. Für `level > MAX_LEVEL` gilt `MAX_LEVEL`.
pub fn level_size(width: u32, height: u32, level: u32) -> (u32, u32) {
    let factor = 1_u32 << level.min(MAX_LEVEL);
    (width.div_ceil(factor), height.div_ceil(factor))
}

/// Kleinste Stufe, in der beide Kanten höchstens `max_side` Pixel haben (`max_side` 0 zählt als 1).
/// Höchstens [`MAX_LEVEL`].
pub fn overview_level(width: u32, height: u32, max_side: u32) -> u32 {
    let limit = max_side.max(1);
    for level in 0..=MAX_LEVEL {
        let (w, h) = level_size(width, height, level);
        if w <= limit && h <= limit {
            return level;
        }
    }
    MAX_LEVEL
}

/// Anzahl der Kacheln je Richtung (Spalten, Zeilen) in Stufe `level`.
pub fn tile_grid(width: u32, height: u32, level: u32) -> (u32, u32) {
    let (lw, lh) = level_size(width, height, level);
    (lw.div_ceil(TILE_SIZE), lh.div_ceil(TILE_SIZE))
}

struct TilePlan {
    img_w: usize,
    img_h: usize,
    row_order: RowOrder,
    format: SampleFormat,
    bps: usize,
    src_row_bytes: usize,
    dst_row_bytes: usize,
    tile_x0: usize,
    tile_y0: usize,
    tile_w: usize,
    factor: usize,
}

impl FitsImage {
    /// Kachel `(x, y)` der Stufe `level` als Little-Endian-`f32`.
    ///
    /// - Reihenfolge: Kanäle hintereinander (ganze R-Ebene, dann G, dann B), in jeder Ebene die Zeilen von oben
    ///   nach unten **am Bildschirm**. Bei der üblichen Zeilenreihenfolge `BottomUp` ist die letzte gespeicherte
    ///   Zeile also die oberste.
    /// - Werte wie bei [`FitsImage::channel`]: Ganzzahlbilder auf 0..1, Kommazahlen unverändert, auch < 0 und > 1.
    /// - Jeder Wert ist der Mittelwert der zusammengefassten Quellpixel (siehe [`level_size`]). NaN wird übersprungen,
    ///   sind alle NaN, ist das Ergebnis NaN. In Stufe 0 sind es genau die Quellpixel.
    /// - `out` wird geleert und neu gefüllt (danach `channels * width * height * 4` Bytes), damit der Aufrufer
    ///   Puffer wiederverwenden kann.
    /// - Liest nur die Zeilen und Spalten, die die Kachel braucht, direkt aus der eingeblendeten Datei,
    ///   zeilenweise parallel (rayon). Nie das ganze Bild auf einmal in den Speicher.
    ///
    /// Fehler (`FitsError::Unsupported`): `level > MAX_LEVEL`, Kachel außerhalb von [`tile_grid`].
    pub fn read_tile_le(&self, level: u32, x: u32, y: u32, out: &mut Vec<u8>) -> Result<TileInfo, FitsError> {
        if level > MAX_LEVEL {
            return Err(FitsError::Unsupported(format!(
                "Kachelstufe {level} überschreitet das Maximum {MAX_LEVEL}"
            )));
        }

        let layout = self.layout();
        let (level_w, level_h) = level_size(layout.width, layout.height, level);
        let (grid_x, grid_y) = tile_grid(layout.width, layout.height, level);
        if x >= grid_x || y >= grid_y {
            return Err(FitsError::Unsupported(format!(
                "Kachel ({x}, {y}) liegt außerhalb des Rasters {grid_x}x{grid_y} (Stufe {level})"
            )));
        }

        let format = SampleFormat::try_from_layout(layout)?;
        let mut planes = Vec::with_capacity(layout.channels as usize);
        for ch in 0..layout.channels {
            planes.push(self.channel_bytes(ch)?);
        }

        let tile_x0 = x * TILE_SIZE;
        let tile_y0 = y * TILE_SIZE;
        let tile_w = (level_w - tile_x0).min(TILE_SIZE);
        let tile_h = (level_h - tile_y0).min(TILE_SIZE);

        let tile_w_usize = tile_w as usize;
        let tile_h_usize = tile_h as usize;
        let dst_row_bytes = tile_w_usize
            .checked_mul(4)
            .ok_or_else(|| FitsError::Unsupported("Kachelgröße läuft über".into()))?;
        let dst_plane_bytes = dst_row_bytes
            .checked_mul(tile_h_usize)
            .ok_or_else(|| FitsError::Unsupported("Kachelgröße läuft über".into()))?;
        let total_bytes = dst_plane_bytes
            .checked_mul(layout.channels as usize)
            .ok_or_else(|| FitsError::Unsupported("Kachelgröße läuft über".into()))?;

        let bps = layout.bytes_per_sample();
        let img_w = layout.width as usize;
        let img_h = layout.height as usize;
        let plan = TilePlan {
            img_w,
            img_h,
            row_order: layout.row_order,
            format,
            bps,
            src_row_bytes: img_w * bps,
            dst_row_bytes,
            tile_x0: tile_x0 as usize,
            tile_y0: tile_y0 as usize,
            tile_w: tile_w_usize,
            factor: 1_usize << level,
        };

        out.resize(total_bytes, 0);

        for (dst_plane, src_plane) in out.chunks_exact_mut(dst_plane_bytes).zip(planes) {
            if level == 0 {
                fill_plane_level0(&plan, src_plane, dst_plane);
            } else {
                fill_plane_downsampled(&plan, src_plane, dst_plane);
            }
        }

        Ok(TileInfo { width: tile_w, height: tile_h, channels: layout.channels })
    }
}

fn fill_plane_level0(plan: &TilePlan, src_plane: &[u8], dst_plane: &mut [u8]) {
    let src_x_byte_offset = plan.tile_x0 * plan.bps;
    let src_slice_bytes = plan.tile_w * plan.bps;

    dst_plane.par_chunks_exact_mut(plan.dst_row_bytes).enumerate().for_each(|(ty, dst_row)| {
        let screen_y = plan.tile_y0 + ty;
        let file_y = match plan.row_order {
            RowOrder::TopDown => screen_y,
            RowOrder::BottomUp => plan.img_h - 1 - screen_y,
        };
        let row_start = file_y * plan.src_row_bytes + src_x_byte_offset;
        let src_slice = &src_plane[row_start..row_start + src_slice_bytes];
        decode_row_to_le_bytes(plan.format, src_slice, dst_row);
    });
}

fn fill_plane_downsampled(plan: &TilePlan, src_plane: &[u8], dst_plane: &mut [u8]) {
    let src_x0 = plan.tile_x0 * plan.factor;
    let src_x1 = (plan.tile_x0 + plan.tile_w).saturating_mul(plan.factor).min(plan.img_w);
    let src_cols = src_x1 - src_x0;
    let full_blocks = src_cols / plan.factor;
    let rem_cols = src_cols % plan.factor;
    let src_x_byte_offset = src_x0 * plan.bps;
    let full_bytes = full_blocks * plan.factor * plan.bps;
    let rem_bytes = rem_cols * plan.bps;

    dst_plane.par_chunks_exact_mut(plan.dst_row_bytes).enumerate().for_each_init(
        || (vec![0.0_f64; plan.tile_w], vec![0_u64; plan.tile_w]),
        |(sums, counts), (ty, dst_row)| {
            sums.fill(0.0);
            counts.fill(0);

            let level_y = plan.tile_y0 + ty;
            let screen_y0 = level_y * plan.factor;
            let screen_y1 = (level_y + 1).saturating_mul(plan.factor).min(plan.img_h);
            // Bei BottomUp liegen die unteren Bildschirmzeilen am Dateianfang; aufsteigende
            // Dateizeilen liefern dieselbe Zeilenmenge bei vorwärtslaufendem Speicherzugriff.
            let file_rows = match plan.row_order {
                RowOrder::TopDown => screen_y0..screen_y1,
                RowOrder::BottomUp => (plan.img_h - screen_y1)..(plan.img_h - screen_y0),
            };

            for file_y in file_rows {
                let row_start = file_y * plan.src_row_bytes + src_x_byte_offset;
                if full_blocks > 0 {
                    let full_slice = &src_plane[row_start..row_start + full_bytes];
                    accumulate_row_blocks(
                        plan.format,
                        full_slice,
                        plan.factor,
                        &mut sums[..full_blocks],
                        &mut counts[..full_blocks],
                    );
                }
                if rem_cols > 0 {
                    let rem_start = row_start + full_bytes;
                    let rem_slice = &src_plane[rem_start..rem_start + rem_bytes];
                    accumulate_row_blocks(
                        plan.format,
                        rem_slice,
                        rem_cols,
                        &mut sums[full_blocks..],
                        &mut counts[full_blocks..],
                    );
                }
            }

            for ((dst_px, &sum), &cnt) in
                dst_row.as_chunks_mut::<4>().0.iter_mut().zip(sums.iter()).zip(counts.iter())
            {
                let val = if cnt > 0 { (sum / cnt as f64) as f32 } else { f32::NAN };
                *dst_px = val.to_le_bytes();
            }
        },
    );
}
