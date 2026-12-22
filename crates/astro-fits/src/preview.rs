//! Verkleinerte 8-Bit-Bilder für Bibliothek und Himmelskarte.

use crate::{
    FitsError, FitsImage, Planar, RowOrder, StretchParams, autostretch, channel_stats, looks_linear,
};
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder};
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageEncoder, ImageError, ImageReader, RgbImage};
use rayon::prelude::*;
use std::path::Path;

/// RGB, 3 Bytes je Pixel, **oberste Zeile zuerst** (wie JPG und Bildschirm).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgb8 {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PreviewStretch {
    /// Werte nur auf 0..1 begrenzen. Richtig für fertig bearbeitete Bilder.
    None,
    Auto {
        linked: bool,
    },
    /// Autostretch (unverknüpfte Kanäle) nur, wenn das Bild linear aussieht.
    IfLinear,
    /// Vorgegebene Werte, z. B. aus einer Stichprobe der vollen Auflösung: So sehen alle Größen gleich hell aus.
    /// Werte aus der gemittelten Verkleinerung fallen je nach Faktor verschieden aus.
    Fixed(StretchParams),
}

#[derive(Debug, Clone, Copy)]
pub struct PreviewOptions {
    /// Längste Kante in Pixeln. Kleinere Bilder werden nicht vergrößert.
    pub max_side: u32,
    pub stretch: PreviewStretch,
}

/// Erst ganzzahlig grob verkleinern ([`FitsImage::downsampled`], Faktor so, dass das Zwischenbild noch
/// mindestens `max_side` groß ist), dann mit `fast_image_resize` (Lanczos3) auf die Zielgröße.
/// Farbkamera-Rohbilder laufen über [`FitsImage::debayer_half`]. Graustufen werden zu R = G = B.
/// `RowOrder::BottomUp` wird hier gespiegelt, damit oben wirklich oben ist.
pub fn fits_preview(image: &FitsImage, options: PreviewOptions) -> Result<Rgb8, FitsError> {
    if options.max_side == 0 {
        return Err(FitsError::Unsupported("max_side muss mindestens 1 sein".into()));
    }

    let (planar, dst_w, dst_h) = if let Some(debayered) = image.debayer_half() {
        let planar = debayered?;
        let (dst_w, dst_h) = fit_within(planar.width, planar.height, options.max_side);
        (planar, dst_w, dst_h)
    } else {
        let layout = image.layout();
        let (dst_w, dst_h) = fit_within(layout.width, layout.height, options.max_side);
        let long_side = layout.width.max(layout.height);
        let short_side = layout.width.min(layout.height);
        let factor = if long_side <= options.max_side {
            1
        } else {
            (long_side / options.max_side).min(short_side).max(1)
        };
        let planar = image.downsampled(factor)?;
        (planar, dst_w, dst_h)
    };

    let stretch = resolve_stretch(&planar, options.stretch);
    let rgb = planar_to_rgb8(&planar, &stretch);
    resize_rgb8(rgb, dst_w, dst_h)
}

/// Vorschau aus JPG, PNG oder TIFF. Beachtet die EXIF-Drehung (Werte 1 bis 8). 16-Bit-Bilder werden auf
/// 8 Bit gebracht, Transparenz wird auf Schwarz gelegt. Kein Limit bei der Bildgröße (Bilder mit 60 MP sind normal).
pub fn raster_preview(path: &Path, max_side: u32) -> Result<Rgb8, FitsError> {
    if max_side == 0 {
        return Err(FitsError::Unsupported("max_side muss mindestens 1 sein".into()));
    }

    let mut reader = ImageReader::open(path)
        .map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?
        .with_guessed_format()
        .map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?;
    reader.no_limits();

    let mut decoder = reader.into_decoder().map_err(|err| map_image_error(path, err))?;
    let orientation = read_orientation(&mut decoder);
    let dyn_img = DynamicImage::from_decoder(decoder).map_err(|err| map_image_error(path, err))?;
    if dyn_img.width() == 0 || dyn_img.height() == 0 {
        return Err(FitsError::Raster("Bild hat Größe 0".into()));
    }

    let mut rgb = dynamic_to_rgb8(dyn_img);
    if orientation != Orientation::NoTransforms {
        rgb = apply_orientation_rgb8(rgb, orientation)?;
    }

    let (dst_w, dst_h) = fit_within(rgb.width, rgb.height, max_side);
    resize_rgb8(rgb, dst_w, dst_h)
}

/// Größe eines JPG, PNG oder TIFF nach EXIF-Drehung, ohne das Bild zu dekodieren.
pub fn raster_size(path: &Path) -> Result<(u32, u32), FitsError> {
    let mut reader = ImageReader::open(path)
        .map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?
        .with_guessed_format()
        .map_err(|source| FitsError::Io { path: path.to_path_buf(), source })?;
    reader.no_limits();

    let mut decoder = reader.into_decoder().map_err(|err| map_image_error(path, err))?;
    let (w, h) = decoder.dimensions();
    let orientation = read_orientation(&mut decoder);
    Ok(oriented_dimensions(w, h, orientation))
}

/// JPEG mit Qualität 1..=100.
pub fn encode_jpeg(image: &Rgb8, quality: u8) -> Result<Vec<u8>, FitsError> {
    if !(1..=100).contains(&quality) {
        return Err(FitsError::Unsupported(format!(
            "JPEG-Qualität muss zwischen 1 und 100 liegen, war {quality}"
        )));
    }
    if image.width == 0 || image.height == 0 {
        return Err(FitsError::Raster("Leeres Bild kann nicht als JPEG gespeichert werden".into()));
    }

    let expected_len = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| FitsError::Raster("Bildmaße zu groß für JPEG".into()))?;
    if image.pixels.len() != expected_len {
        return Err(FitsError::Raster(format!(
            "Pixelpuffer hat {} Bytes, erwartet {expected_len} ({}x{} RGB)",
            image.pixels.len(),
            image.width,
            image.height
        )));
    }

    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder
        .encode(&image.pixels, image.width, image.height, ExtendedColorType::Rgb8)
        .map_err(|err| FitsError::Raster(err.to_string()))?;
    Ok(out)
}

/// Größe, die [`fits_preview`] und [`raster_preview`] für ein Bild mit `width`×`height` liefern. Die Himmelskarte
/// braucht sie vorab, um die Himmelskoordinaten passend zu skalieren.
pub fn preview_size(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    fit_within(width, height, max_side.max(1))
}

/// Bringt ein Bild auf genau diese Größe (Lanczos3), etwa wenn Rundung oder Debayer um ein Pixel abweichen.
pub fn resize_exact(image: Rgb8, width: u32, height: u32) -> Result<Rgb8, FitsError> {
    if width == 0 || height == 0 {
        return Err(FitsError::Raster("Zielgröße 0 ist nicht möglich".into()));
    }
    resize_rgb8(image, width, height)
}

/// PNG mit weichen Kanten für die Himmelskarte: Die Deckkraft steigt von jedem Rand über `feather` Pixel weich an
/// (Smoothstep), so geht das Foto ohne harte Kante in den Himmel über. `feather = 0` ergibt ein undurchsichtiges Bild.
pub fn encode_png_soft_edges(image: &Rgb8, feather: u32) -> Result<Vec<u8>, FitsError> {
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 {
        return Err(FitsError::Raster("Leeres Bild kann nicht als PNG gespeichert werden".into()));
    }
    if w.checked_mul(h).and_then(|n| n.checked_mul(3)) != Some(image.pixels.len()) {
        return Err(FitsError::Raster(format!("Pixelpuffer passt nicht zu {w}x{h} RGB")));
    }
    let ramp = |n: u32| -> Vec<f32> { (0..n).map(|i| edge_weight(i, n, feather)).collect() };
    let (ramp_x, ramp_y) = (ramp(image.width), ramp(image.height));
    let mut rgba = vec![0u8; w * h * 4];
    rgba.par_chunks_exact_mut(w * 4).zip(image.pixels.par_chunks_exact(w * 3)).zip(ramp_y.par_iter()).for_each(
        |((dst, src), &weight_y)| {
            for ((out, pixel), &weight_x) in
                dst.as_chunks_mut::<4>().0.iter_mut().zip(src.as_chunks::<3>().0).zip(&ramp_x)
            {
                out[..3].copy_from_slice(pixel);
                out[3] = (weight_x * weight_y * 255.0).round() as u8;
            }
        },
    );
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, PngFilter::Adaptive)
        .write_image(&rgba, image.width, image.height, ExtendedColorType::Rgba8)
        .map_err(|err| FitsError::Raster(err.to_string()))?;
    Ok(out)
}

/// Deckkraft eines Pixels in Zeile oder Spalte `index` von `count`, gemessen ab der Pixelmitte zum nächsten Rand.
fn edge_weight(index: u32, count: u32, feather: u32) -> f32 {
    if feather == 0 {
        return 1.0;
    }
    let distance = index.min(count - 1 - index) as f32 + 0.5;
    let t = (distance / feather as f32).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

fn resolve_stretch(planar: &Planar, mode: PreviewStretch) -> StretchParams {
    match mode {
        PreviewStretch::None => StretchParams::IDENTITY,
        PreviewStretch::Auto { linked } => {
            let stats = collect_channel_stats(planar);
            autostretch(&stats, linked)
        }
        PreviewStretch::IfLinear => {
            let stats = collect_channel_stats(planar);
            if looks_linear(&stats) { autostretch(&stats, false) } else { StretchParams::IDENTITY }
        }
        PreviewStretch::Fixed(params) => params,
    }
}

fn collect_channel_stats(planar: &Planar) -> Vec<crate::ChannelStats> {
    (0..planar.channels).map(|ch| channel_stats(planar.channel(ch))).collect()
}

fn planar_to_rgb8(planar: &Planar, stretch: &StretchParams) -> Rgb8 {
    let w = planar.width as usize;
    let h = planar.height as usize;
    let mut pixels = vec![0u8; w * h * 3];
    let flip_y = planar.row_order == RowOrder::BottomUp;

    if planar.channels == 3 {
        let r_plane = planar.channel(0);
        let g_plane = planar.channel(1);
        let b_plane = planar.channel(2);
        pixels.par_chunks_exact_mut(w * 3).enumerate().for_each(|(dst_y, dst_row)| {
            let src_y = if flip_y { h - 1 - dst_y } else { dst_y };
            let row_offset = src_y * w;
            let r_row = &r_plane[row_offset..row_offset + w];
            let g_row = &g_plane[row_offset..row_offset + w];
            let b_row = &b_plane[row_offset..row_offset + w];
            for (((dst, &rv), &gv), &bv) in dst_row
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(r_row.iter())
                .zip(g_row.iter())
                .zip(b_row.iter())
            {
                dst[0] = f32_to_u8(stretch.apply(0, rv));
                dst[1] = f32_to_u8(stretch.apply(1, gv));
                dst[2] = f32_to_u8(stretch.apply(2, bv));
            }
        });
    } else {
        let gray_plane = planar.channel(0);
        pixels.par_chunks_exact_mut(w * 3).enumerate().for_each(|(dst_y, dst_row)| {
            let src_y = if flip_y { h - 1 - dst_y } else { dst_y };
            let row_offset = src_y * w;
            let gray_row = &gray_plane[row_offset..row_offset + w];
            for (dst, &gv) in dst_row.as_chunks_mut::<3>().0.iter_mut().zip(gray_row.iter()) {
                let v = f32_to_u8(stretch.apply(0, gv));
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
            }
        });
    }

    Rgb8 { width: planar.width, height: planar.height, pixels }
}

fn fit_within(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    if width <= max_side && height <= max_side {
        return (width, height);
    }
    if width >= height {
        let dst_h =
            ((u64::from(height) * u64::from(max_side)) as f64 / f64::from(width)).round().max(1.0) as u32;
        (max_side, dst_h)
    } else {
        let dst_w =
            ((u64::from(width) * u64::from(max_side)) as f64 / f64::from(height)).round().max(1.0) as u32;
        (dst_w, max_side)
    }
}

fn resize_rgb8(src: Rgb8, dst_w: u32, dst_h: u32) -> Result<Rgb8, FitsError> {
    if src.width == dst_w && src.height == dst_h {
        return Ok(src);
    }

    let src_view = ImageRef::new(src.width, src.height, &src.pixels, PixelType::U8x3)
        .map_err(|err| FitsError::Raster(format!("Quellbild ungültig: {err}")))?;
    let mut dst_img = Image::new(dst_w, dst_h, PixelType::U8x3);
    let mut resizer = Resizer::new();
    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    resizer
        .resize(&src_view, &mut dst_img, &options)
        .map_err(|err| FitsError::Raster(format!("Skalierung fehlgeschlagen: {err}")))?;

    Ok(Rgb8 { width: dst_w, height: dst_h, pixels: dst_img.into_vec() })
}

fn apply_orientation_rgb8(rgb: Rgb8, orientation: Orientation) -> Result<Rgb8, FitsError> {
    let img = RgbImage::from_raw(rgb.width, rgb.height, rgb.pixels)
        .ok_or_else(|| FitsError::Raster("Ungültige Pixelpuffergröße".into()))?;
    let mut dyn_img = DynamicImage::ImageRgb8(img);
    dyn_img.apply_orientation(orientation);
    let oriented = dyn_img.into_rgb8();
    Ok(Rgb8 { width: oriented.width(), height: oriented.height(), pixels: oriented.into_raw() })
}

fn dynamic_to_rgb8(img: DynamicImage) -> Rgb8 {
    let width = img.width();
    let height = img.height();
    let pixel_count = width as usize * height as usize;

    // image::DynamicImage::into_rgb8 verwirft den Alphakanal statt auf Schwarz zu mischen;
    // deshalb behandeln wir Varianten mit Transparenz ausdrücklich selbst.
    match img {
        DynamicImage::ImageRgb8(buf) => Rgb8 { width, height, pixels: buf.into_raw() },
        DynamicImage::ImageLuma8(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_iter()).for_each(|(dst, &l)| {
                dst[0] = l;
                dst[1] = l;
                dst[2] = l;
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageLumaA8(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(2)).for_each(|(dst, src)| {
                let v = blend_u8_on_black(src[0], src[1]);
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageRgba8(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(4)).for_each(|(dst, src)| {
                let a = src[3];
                dst[0] = blend_u8_on_black(src[0], a);
                dst[1] = blend_u8_on_black(src[1], a);
                dst[2] = blend_u8_on_black(src[2], a);
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageLuma16(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_iter()).for_each(|(dst, &l)| {
                let v = u16_to_u8(l);
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageLumaA16(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(2)).for_each(|(dst, src)| {
                let v = blend_u16_on_black(src[0], src[1]);
                dst[0] = v;
                dst[1] = v;
                dst[2] = v;
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageRgb16(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(3)).for_each(|(dst, src)| {
                dst[0] = u16_to_u8(src[0]);
                dst[1] = u16_to_u8(src[1]);
                dst[2] = u16_to_u8(src[2]);
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageRgba16(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(4)).for_each(|(dst, src)| {
                let a = src[3];
                dst[0] = blend_u16_on_black(src[0], a);
                dst[1] = blend_u16_on_black(src[1], a);
                dst[2] = blend_u16_on_black(src[2], a);
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageRgb32F(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(3)).for_each(|(dst, src)| {
                dst[0] = f32_to_u8(src[0]);
                dst[1] = f32_to_u8(src[1]);
                dst[2] = f32_to_u8(src[2]);
            });
            Rgb8 { width, height, pixels }
        }
        DynamicImage::ImageRgba32F(buf) => {
            let mut pixels = vec![0u8; pixel_count * 3];
            pixels.par_chunks_exact_mut(3).zip(buf.as_raw().par_chunks_exact(4)).for_each(|(dst, src)| {
                let a = clamp_unit(src[3]);
                dst[0] = f32_to_u8(clamp_unit(src[0]) * a);
                dst[1] = f32_to_u8(clamp_unit(src[1]) * a);
                dst[2] = f32_to_u8(clamp_unit(src[2]) * a);
            });
            Rgb8 { width, height, pixels }
        }
        other => {
            if other.has_alpha() {
                dynamic_to_rgb8(DynamicImage::ImageRgba8(other.into_rgba8()))
            } else {
                let rgb = other.into_rgb8();
                Rgb8 { width: rgb.width(), height: rgb.height(), pixels: rgb.into_raw() }
            }
        }
    }
}

/// EXIF-Drehung, auch aus leicht beschädigten Blöcken. Alle Crates lesen sie hier, sonst drehte eins, was das andere
/// liegen lässt.
pub fn read_orientation<D: ImageDecoder>(decoder: &mut D) -> Orientation {
    let from_exif = decoder.exif_metadata().ok().flatten().and_then(orientation_from_exif_bytes);
    from_exif.unwrap_or_else(|| decoder.orientation().unwrap_or(Orientation::NoTransforms))
}

fn orientation_from_exif_bytes(bytes: Vec<u8>) -> Option<Orientation> {
    let exif_data = exif::Reader::new()
        .continue_on_error(true)
        .read_raw(bytes)
        .or_else(|err| match err {
            exif::Error::PartialResult(partial) => Ok(partial.into_inner().0),
            other => Err(other),
        })
        .ok()?;
    let field = exif_data.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?;
    let val = field.value.get_uint(0)?;
    let code = u8::try_from(val).ok()?;
    Orientation::from_exif(code)
}

fn oriented_dimensions(w: u32, h: u32, orientation: Orientation) -> (u32, u32) {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (h, w),
        Orientation::NoTransforms
        | Orientation::Rotate180
        | Orientation::FlipHorizontal
        | Orientation::FlipVertical => (w, h),
    }
}

fn map_image_error(path: &Path, err: ImageError) -> FitsError {
    match err {
        ImageError::IoError(source) => FitsError::Io { path: path.to_path_buf(), source },
        other => FitsError::Raster(other.to_string()),
    }
}

fn clamp_unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

fn f32_to_u8(v: f32) -> u8 {
    (clamp_unit(v) * 255.0).round() as u8
}

fn u16_to_u8(v: u16) -> u8 {
    ((u32::from(v) + 128) / 257) as u8
}

fn blend_u8_on_black(c: u8, a: u8) -> u8 {
    ((u16::from(c) * u16::from(a) + 127) / 255) as u8
}

fn blend_u16_on_black(c: u16, a: u16) -> u8 {
    const DENOM: u64 = 65535 * 65535;
    let num = u64::from(c) * u64::from(a) * 255 + DENOM / 2;
    (num / DENOM) as u8
}
