//! Plate Solving: Himmelskoordinaten für Bilder bestimmen, die keine haben (vor allem fertige JPGs).
//!
//! Erster Weg ist `seiza` mit dem lokalen Sternkatalog und einem Hinweis auf Position und Maßstab. Ersatzweg ist
//! Sirils Kommandozeile `siril-cli`, die immer mit einer Kopie des Bildes und einer kopierten Konfiguration in einem
//! eigenen Arbeitsordner läuft, damit beim Nutzer nichts verändert wird.

use crate::wcs::{Sip, Wcs, wrap_degrees};
use astro_fits::{FitsImage, Header, Layout, Planar, RowOrder, autostretch, channel_stats, raster_size};
use image::metadata::Orientation;
use image::{DynamicImage, GrayImage, ImageDecoder, ImageReader, Limits};
use seiza::catalog::TileCatalog;
use seiza::detect::{
    DetectBackend, DetectConfig, DetectedStar, detect_stars, detect_stars_luma_f32, refine_centroids,
};
use seiza::solve::{SolveHint as SeizaSolveHint, solve as seiza_solve};
use seiza::wcs::{Sip as SeizaSip, Wcs as SeizaWcs};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const STAR_CATALOG_NAME: &str = "stars-lite-tycho2.bin";
const SEIZA_MAX_STARS: usize = 600;
const SEIZA_SCALE_TOLERANCE: f64 = 0.25;
const SEIZA_SIP_ORDER: u8 = 3;
const FITS_BIN_ABOVE_PIXELS: u64 = 20_000_000;
const MAX_RASTER_BYTES: u64 = 4 << 30;

const SIRIL_FOCAL_MM: f64 = 160.0;
const ARCSEC_PER_RAD_UM_MM: f64 = 206.265;
const SIRIL_TAIL_LINES: usize = 12;
const MAX_SIRIL_OUTPUT_BYTES: usize = 512 * 1024;
const SIRIL_OUTPUT_CANDIDATES: [&str; 3] = ["geloest.fit", "geloest.fits", "geloest.fts"];

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Was über das Bild bekannt ist, bevor es gelöst wird.
#[derive(Debug, Clone, PartialEq)]
pub struct SolveHint {
    /// Ungefähre Bildmitte (RA, Dec) in Grad, z. B. die Katalogposition des Projektobjekts.
    pub center: (f64, f64),
    /// So weit darf die echte Bildmitte von `center` entfernt sein, in Grad.
    pub radius_deg: f64,
    /// Zu probierende Maßstäbe in Bogensekunden je Pixel, der wahrscheinlichste zuerst (z. B. 1,84 und 3,68).
    pub scales_arcsec: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SolveMethod {
    Seiza,
    Siril,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Solved {
    /// Lösung für das Bild in seinen eigenen Maßen, in der Konvention von [`Wcs`] mit `top_down: false`
    /// (FITS-Zählung, Zeile 1 unten), wie bei Siril-FITS. `sky_to_image` liefert also Bildpunkte ab der oberen
    /// linken Ecke des Bildes, wie es am Bildschirm steht.
    pub wcs: Wcs,
    /// Anzahl der zugeordneten Sterne, `None`, wenn der Weg das nicht meldet.
    pub matched_stars: Option<usize>,
    pub method: SolveMethod,
    pub duration: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum SolveError {
    #[error("Bild nicht lesbar: {0}")]
    Read(String),
    #[error("Sternkatalog nicht lesbar: {0}")]
    Catalog(String),
    #[error("Keine Lösung gefunden: {0}")]
    NotSolved(String),
    #[error("Siril: {0}")]
    Siril(String),
    #[error("Abgebrochen")]
    Cancelled,
}

/// Löst mit `seiza` gegen den Sternkatalog `stars-lite-tycho2.bin` im Ordner `catalogs`, um `hint` herum
/// (kein Blindlösen, dafür fehlt der Blindindex). Funktioniert für FITS, JPG, PNG und TIFF.
/// `cancel` wird zwischen den Maßstäben geprüft.
pub fn solve_with_seiza(
    image: &Path,
    catalogs: &Path,
    hint: &SolveHint,
    cancel: &AtomicBool,
) -> Result<Solved, SolveError> {
    let started = Instant::now();
    check_cancelled(cancel)?;
    let scales = validate_hint(hint)?;

    let prepared = prepare_image(image, cancel)?;
    check_cancelled(cancel)?;

    let star_path =
        if catalogs.is_file() { catalogs.to_path_buf() } else { catalogs.join(STAR_CATALOG_NAME) };
    let catalog = TileCatalog::open(&star_path)
        .map_err(|err| SolveError::Catalog(format!("{}: {err}", star_path.display())))?;

    let search = SearchArea {
        center: (wrap_degrees(hint.center.0), hint.center.1),
        radius_deg: hint.radius_deg,
        dimensions: (prepared.width, prepared.height),
    };

    let first_attempt = try_solve_scales(&prepared.first_stars, &catalog, search, &scales, cancel);
    let solution = match first_attempt {
        Ok(solution) => solution,
        Err(SolveError::Cancelled) => return Err(SolveError::Cancelled),
        Err(first_err) => match prepared.retry {
            RetryDetection::None => return Err(first_err),
            retry => {
                check_cancelled(cancel)?;
                let retry_stars = run_retry_detection(retry);
                try_solve_scales(&retry_stars, &catalog, search, &scales, cancel)?
            }
        },
    };

    let wcs = seiza_wcs_to_ours(&solution.wcs, prepared.width, prepared.height, prepared.top_down);
    if !wcs_is_valid(&wcs) {
        return Err(SolveError::NotSolved("Ungültige oder singuläre WCS-Lösung".into()));
    }
    Ok(Solved {
        wcs,
        matched_stars: Some(solution.matched_stars),
        method: SolveMethod::Seiza,
        duration: started.elapsed(),
    })
}

/// Löst mit `siril-cli` (Befehl `platesolve` mit Hinweis und lokalem Katalog). `work` ist ein leerer, eigener
/// Arbeitsordner; dorthin kommen die Kopie des Bildes, die kopierte Konfiguration (`siril_config`, falls vorhanden)
/// und das Skript. Der Aufrufer löscht ihn danach. Bricht nach `timeout` ab.
pub fn solve_with_siril(
    image: &Path,
    siril_cli: &Path,
    siril_config: Option<&Path>,
    hint: &SolveHint,
    work: &Path,
    timeout: Duration,
) -> Result<Solved, SolveError> {
    let started = Instant::now();
    let scales = validate_hint(hint)?;
    let is_fits = looks_like_fits(image)?;
    let orig_size = read_image_size(image, is_fits)?;

    fs::create_dir_all(work)
        .map_err(|err| SolveError::Siril(format!("Arbeitsordner {} nicht anlegbar: {err}", work.display())))?;

    let copy_name = copy_for_siril(image, is_fits, work)?;

    let copied_ini = match siril_config {
        Some(cfg) => {
            let target = work.join("siril.ini");
            fs::copy(cfg, &target).map_err(|err| {
                SolveError::Siril(format!("Konfiguration {} nicht kopierbar: {err}", cfg.display()))
            })?;
            Some(target)
        }
        None => None,
    };

    let script_path = work.join("loesen.ssf");
    let deadline = started.checked_add(timeout);
    let mut last_error: Option<SolveError> = None;

    for &scale in &scales {
        for candidate in SIRIL_OUTPUT_CANDIDATES {
            let _ = fs::remove_file(work.join(candidate));
        }
        let script = build_siril_script(&copy_name, hint.center, scale);
        fs::write(&script_path, script)
            .map_err(|err| SolveError::Siril(format!("Skript nicht schreibbar: {err}")))?;

        let remaining = match deadline {
            Some(limit) => limit.checked_duration_since(Instant::now()).unwrap_or(Duration::ZERO),
            None => timeout,
        };
        if remaining.is_zero() {
            return Err(SolveError::Siril(format!(
                "Zeitüberschreitung nach {:.1} s",
                timeout.as_secs_f64()
            )));
        }

        let output = run_siril_cli(siril_cli, copied_ini.as_deref(), work, &script_path, remaining)?;
        match parse_siril_result(work, orig_size, is_fits, &output) {
            Ok((wcs, matched_stars)) => {
                return Ok(Solved {
                    wcs,
                    matched_stars,
                    method: SolveMethod::Siril,
                    duration: started.elapsed(),
                });
            }
            Err(err) => last_error = Some(err),
        }
    }

    Err(last_error.unwrap_or_else(|| SolveError::Siril("Keine Lösung gefunden".into())))
}

// ---------------------------------------------------------------------------
// seiza-Vorbereitung, Erkennung und Umrechnung
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct SearchArea {
    center: (f64, f64),
    radius_deg: f64,
    dimensions: (u32, u32),
}

struct FitsLinear {
    /// Lineare Luminanz in Dateireihenfolge (NaN bleibt für `refine_centroids` erhalten).
    luma: Vec<f32>,
    width: u32,
    height: u32,
    binning: u32,
}

enum RetryDetection {
    None,
    LinearFits(FitsLinear),
    FloatRaster(DynamicImage),
}

struct PreparedImage {
    width: u32,
    height: u32,
    /// `true`, wenn Zeile 0 im Erkennungspuffer oben am Bildschirm liegt (Rasterbild oder TOP-DOWN-FITS).
    top_down: bool,
    first_stars: Vec<DetectedStar>,
    retry: RetryDetection,
}

fn check_cancelled(cancel: &AtomicBool) -> Result<(), SolveError> {
    if cancel.load(Ordering::Relaxed) { Err(SolveError::Cancelled) } else { Ok(()) }
}

fn validate_hint(hint: &SolveHint) -> Result<Vec<f64>, SolveError> {
    if !hint.center.0.is_finite()
        || !hint.center.1.is_finite()
        || !(-90.0..=90.0).contains(&hint.center.1)
    {
        return Err(SolveError::NotSolved("Ungültige Suchposition im Hinweis".into()));
    }
    if !hint.radius_deg.is_finite() || hint.radius_deg < 0.0 {
        return Err(SolveError::NotSolved("Ungültiger Suchradius im Hinweis".into()));
    }
    let scales: Vec<f64> =
        hint.scales_arcsec.iter().copied().filter(|scale| scale.is_finite() && *scale > 0.0).collect();
    if scales.is_empty() {
        return Err(SolveError::NotSolved("Kein gültiger Abbildungsmaßstab angegeben".into()));
    }
    Ok(scales)
}

fn is_fits_extension(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        ext.eq_ignore_ascii_case("fit")
            || ext.eq_ignore_ascii_case("fits")
            || ext.eq_ignore_ascii_case("fts")
    })
}

fn looks_like_fits(path: &Path) -> Result<bool, SolveError> {
    if is_fits_extension(path) {
        return Ok(true);
    }
    let mut file =
        File::open(path).map_err(|err| SolveError::Read(format!("{}: {err}", path.display())))?;
    let mut magic = [0u8; 9];
    let mut filled = 0usize;
    while filled < magic.len() {
        match file.read(&mut magic[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(SolveError::Read(format!("{}: {err}", path.display()))),
        }
    }
    Ok(filled == magic.len() && &magic == b"SIMPLE  =")
}

fn read_image_size(path: &Path, is_fits: bool) -> Result<(u32, u32), SolveError> {
    if is_fits {
        let header = Header::read_from_path(path).map_err(|err| SolveError::Read(err.to_string()))?;
        let layout = Layout::from_header(&header).map_err(|err| SolveError::Read(err.to_string()))?;
        Ok((layout.width, layout.height))
    } else {
        let (width, height) = raster_size(path).map_err(|err| SolveError::Read(err.to_string()))?;
        if width == 0 || height == 0 {
            return Err(SolveError::Read(format!("{}: Bild hat Größe 0", path.display())));
        }
        Ok((width, height))
    }
}

fn base_detect_config() -> DetectConfig {
    DetectConfig { max_stars: SEIZA_MAX_STARS, ..Default::default() }
}

fn binned_detect_config(binning: u32) -> DetectConfig {
    let base = base_detect_config();
    DetectConfig { ignore_border: base.ignore_border.div_ceil(binning.max(1)), ..base }
}

fn prepare_image(path: &Path, cancel: &AtomicBool) -> Result<PreparedImage, SolveError> {
    if looks_like_fits(path)? {
        prepare_fits(path, cancel)
    } else {
        prepare_raster(path, cancel)
    }
}

fn prepare_fits(path: &Path, cancel: &AtomicBool) -> Result<PreparedImage, SolveError> {
    let fits = FitsImage::open(path).map_err(|err| SolveError::Read(err.to_string()))?;
    check_cancelled(cancel)?;
    let layout = *fits.layout();
    let top_down = layout.row_order == RowOrder::TopDown;

    let pixels = u64::from(layout.width) * u64::from(layout.height);
    let is_bayer = layout.channels == 1 && has_bayer_pattern(fits.header());
    let binning = if layout.width >= 32 && layout.height >= 32 && (is_bayer || pixels > FITS_BIN_ABOVE_PIXELS)
    {
        2
    } else {
        1
    };

    let planar = fits.downsampled(binning).map_err(|err| SolveError::Read(err.to_string()))?;
    check_cancelled(cancel)?;
    let (det_w, det_h) = (planar.width, planar.height);
    let luma = planar_to_luma(planar);

    let unit = normalize_unit(&luma);
    let stats = channel_stats(&unit);
    let stretch = autostretch(&[stats], true);
    let stretched_u8: Vec<u8> =
        unit.iter().map(|&v| (stretch.apply(0, v).clamp(0.0, 1.0) * 255.0).round() as u8).collect();

    let linear = FitsLinear { luma, width: det_w, height: det_h, binning };
    let config = binned_detect_config(binning);
    let mut first_stars = GrayImage::from_raw(det_w, det_h, stretched_u8)
        .map(|gray| detect_stars(&DynamicImage::ImageLuma8(gray), &config))
        .unwrap_or_default();
    unbin_and_refine_fits(&mut first_stars, &linear);

    Ok(PreparedImage {
        width: layout.width,
        height: layout.height,
        top_down,
        first_stars,
        retry: RetryDetection::LinearFits(linear),
    })
}

fn prepare_raster(path: &Path, cancel: &AtomicBool) -> Result<PreparedImage, SolveError> {
    let image = open_oriented_raster(path)?;
    check_cancelled(cancel)?;
    let (width, height) = (image.width(), image.height());
    let first_stars = detect_stars(&image, &base_detect_config());
    let retry = if is_converted_8bit_color(&image) {
        RetryDetection::FloatRaster(image)
    } else {
        RetryDetection::None
    };
    Ok(PreparedImage { width, height, top_down: true, first_stars, retry })
}

/// Entpackt noch nichts, kennt aber schon Größe und EXIF-Drehung.
fn raster_decoder(path: &Path) -> Result<(impl ImageDecoder, Orientation), SolveError> {
    let mut reader = ImageReader::open(path)
        .map_err(|err| SolveError::Read(format!("{}: {err}", path.display())))?
        .with_guessed_format()
        .map_err(|err| SolveError::Read(format!("{}: {err}", path.display())))?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_RASTER_BYTES);
    reader.limits(limits);

    let mut decoder =
        reader.into_decoder().map_err(|err| SolveError::Read(format!("{}: {err}", path.display())))?;
    if decoder.total_bytes() > MAX_RASTER_BYTES {
        return Err(SolveError::Read(format!(
            "{}: Bild überschreitet das Speicherlimit ({} Bytes)",
            path.display(),
            decoder.total_bytes()
        )));
    }
    let orientation = astro_fits::read_orientation(&mut decoder);
    Ok((decoder, orientation))
}

fn open_oriented_raster(path: &Path) -> Result<DynamicImage, SolveError> {
    let (decoder, orientation) = raster_decoder(path)?;
    decode_upright(decoder, orientation, path)
}

fn decode_upright(
    decoder: impl ImageDecoder,
    orientation: Orientation,
    path: &Path,
) -> Result<DynamicImage, SolveError> {
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|err| SolveError::Read(format!("{}: {err}", path.display())))?;
    image.apply_orientation(orientation);
    if image.width() == 0 || image.height() == 0 {
        return Err(SolveError::Read(format!("{}: Bild hat Größe 0", path.display())));
    }
    Ok(image)
}

fn is_converted_8bit_color(image: &DynamicImage) -> bool {
    matches!(
        image,
        DynamicImage::ImageLumaA8(_) | DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_)
    )
}

fn has_bayer_pattern(header: &Header) -> bool {
    ["BAYERPAT", "COLORTYP"].iter().any(|key| {
        header.text(key).is_some_and(|pat| {
            let trimmed = pat.trim();
            trimmed.eq_ignore_ascii_case("RGGB")
                || trimmed.eq_ignore_ascii_case("GRBG")
                || trimmed.eq_ignore_ascii_case("GBRG")
                || trimmed.eq_ignore_ascii_case("BGGR")
        })
    })
}

fn planar_to_luma(planar: Planar) -> Vec<f32> {
    if planar.channels == 1 {
        return planar.data;
    }
    let count = planar.width as usize * planar.height as usize;
    let r = &planar.data[..count];
    let g = &planar.data[count..2 * count];
    let b = &planar.data[2 * count..3 * count];
    let mut out = Vec::with_capacity(count);
    for ((&rv, &gv), &bv) in r.iter().zip(g).zip(b) {
        let mut sum = 0.0_f64;
        let mut n = 0_u32;
        for v in [rv, gv, bv] {
            if v.is_finite() {
                sum += f64::from(v);
                n += 1;
            }
        }
        out.push(if n > 0 { (sum / f64::from(n)) as f32 } else { f32::NAN });
    }
    out
}

fn normalize_unit(luma: &[f32]) -> Vec<f32> {
    let mut min = f32::INFINITY;
    let mut max = f32::NEG_INFINITY;
    for &v in luma {
        if v.is_finite() {
            min = min.min(v);
            max = max.max(v);
        }
    }
    if !min.is_finite() || !max.is_finite() {
        return vec![0.0; luma.len()];
    }
    // Liegt das Bild bereits im üblichen Bereich 0..1 (z. B. Siril-FITS), bleibt die Skala unverändert.
    if min >= -0.05 && max <= 1.05 && max > 0.01 {
        return luma.iter().map(|&v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }).collect();
    }
    let span = f64::from(max) - f64::from(min);
    if span <= 1e-12 {
        return vec![0.0; luma.len()];
    }
    let min_f64 = f64::from(min);
    luma.iter()
        .map(|&v| {
            if v.is_finite() { ((f64::from(v) - min_f64) / span).clamp(0.0, 1.0) as f32 } else { 0.0 }
        })
        .collect()
}

fn unbin_and_refine_fits(stars: &mut [DetectedStar], linear: &FitsLinear) {
    if linear.binning > 1 {
        let bin = f64::from(linear.binning);
        let centre = (bin - 1.0) / 2.0;
        let area_scale = linear.binning * linear.binning;
        for star in stars.iter_mut() {
            star.x = star.x * bin + centre;
            star.y = star.y * bin + centre;
            star.area = star.area.saturating_mul(area_scale);
        }
    }
    let w = linear.width as usize;
    let h = linear.height as usize;
    let binning = linear.binning as usize;
    let data = &linear.luma;
    refine_centroids(stars, w, h, binning, &|x, y| data[y * w + x]);
}

fn run_retry_detection(retry: RetryDetection) -> Vec<DetectedStar> {
    match retry {
        RetryDetection::None => Vec::new(),
        RetryDetection::LinearFits(linear) => {
            let unit = normalize_unit(&linear.luma);
            let config = binned_detect_config(linear.binning);
            let mut stars = detect_stars_luma_f32(&unit, linear.width, linear.height, &config);
            unbin_and_refine_fits(&mut stars, &linear);
            stars
        }
        RetryDetection::FloatRaster(image) => {
            detect_stars(&image, &DetectConfig { backend: DetectBackend::F32, ..base_detect_config() })
        }
    }
}

fn try_solve_scales(
    stars: &[DetectedStar],
    catalog: &TileCatalog,
    search: SearchArea,
    scales: &[f64],
    cancel: &AtomicBool,
) -> Result<seiza::solve::Solution, SolveError> {
    if stars.len() < 4 {
        return Err(SolveError::NotSolved(format!(
            "Zu wenige Sterne erkannt ({}, mindestens 4 nötig)",
            stars.len()
        )));
    }
    let mut last_reason = String::new();
    for &scale in scales {
        check_cancelled(cancel)?;
        let seiza_hint = SeizaSolveHint {
            center: search.center,
            radius_deg: search.radius_deg,
            scale_arcsec_px: scale,
            scale_tolerance: SEIZA_SCALE_TOLERANCE,
            sip_order: SEIZA_SIP_ORDER,
        };
        match seiza_solve(stars, catalog, &seiza_hint, search.dimensions) {
            Ok(solution) => return Ok(solution),
            Err(seiza::Error::Cancelled) => return Err(SolveError::Cancelled),
            Err(err) => last_reason = format!("{scale:.2}″/px: {err}"),
        }
    }
    Err(SolveError::NotSolved(if last_reason.is_empty() {
        "Kein Maßstab lieferte eine Lösung".into()
    } else {
        last_reason
    }))
}

/// Rechnet ein `seiza::wcs::Wcs` (0-basierte Pixelmitten in Pufferreihenfolge) in unser [`Wcs`]
/// mit `top_down: false` (FITS-Pixel ab 1, Zeile 1 unten) um.
fn seiza_wcs_to_ours(seiza_wcs: &SeizaWcs, width: u32, height: u32, buffer_top_down: bool) -> Wcs {
    let crval = [wrap_degrees(seiza_wcs.crval.0), seiza_wcs.crval.1];
    let (crpix, cd) = if buffer_top_down {
        (
            [seiza_wcs.crpix.0 + 1.0, f64::from(height) - seiza_wcs.crpix.1],
            [[seiza_wcs.cd[0][0], -seiza_wcs.cd[0][1]], [seiza_wcs.cd[1][0], -seiza_wcs.cd[1][1]]],
        )
    } else {
        ([seiza_wcs.crpix.0 + 1.0, seiza_wcs.crpix.1 + 1.0], seiza_wcs.cd)
    };
    let sip = seiza_wcs.sip.as_ref().and_then(|s| convert_seiza_sip(s, buffer_top_down));
    Wcs { width, height, crval, crpix, cd, sip, top_down: false }
}

fn convert_seiza_sip(sip: &SeizaSip, flip_y: bool) -> Option<Sip> {
    if sip.order < 2 {
        return None;
    }
    let terms = SeizaSip::forward_terms(sip.order);
    let mut a = Vec::new();
    let mut b = Vec::new();
    for (&(p, q), &coeff) in terms.iter().zip(&sip.a) {
        if coeff.is_finite() && coeff != 0.0 {
            // Bei y-Spiegelung (v_f = -v_s): A'(p, q) = (-1)^q * A(p, q).
            let signed = if flip_y && (q & 1) == 1 { -coeff } else { coeff };
            a.push((p, q, signed));
        }
    }
    for (&(p, q), &coeff) in terms.iter().zip(&sip.b) {
        if coeff.is_finite() && coeff != 0.0 {
            // Bei y-Spiegelung (v_f = -v_s, g_f = -g_s): B'(p, q) = (-1)^(q+1) * B(p, q).
            let signed = if flip_y && (q & 1) == 0 { -coeff } else { coeff };
            b.push((p, q, signed));
        }
    }
    (!a.is_empty() || !b.is_empty()).then_some(Sip { a, b })
}

fn ensure_bottom_up(wcs: Wcs) -> Wcs {
    if !wcs.top_down {
        return wcs;
    }
    let crpix = [wcs.crpix[0], f64::from(wcs.height) + 1.0 - wcs.crpix[1]];
    let cd = [[wcs.cd[0][0], -wcs.cd[0][1]], [wcs.cd[1][0], -wcs.cd[1][1]]];
    let sip = wcs.sip.map(|s| Sip {
        a: s.a.into_iter().map(|(p, q, c)| (p, q, if (q & 1) == 1 { -c } else { c })).collect(),
        b: s.b.into_iter().map(|(p, q, c)| (p, q, if (q & 1) == 0 { -c } else { c })).collect(),
    });
    Wcs { crpix, cd, sip, top_down: false, ..wcs }
}

fn wcs_is_valid(wcs: &Wcs) -> bool {
    let det = wcs.cd[0][0] * wcs.cd[1][1] - wcs.cd[0][1] * wcs.cd[1][0];
    det.is_finite()
        && det.abs() > 1e-18
        && wcs.crval[1].abs() <= 90.0
        && wcs.cd.iter().flatten().chain(&wcs.crval).chain(&wcs.crpix).all(|v| v.is_finite())
}

// ---------------------------------------------------------------------------
// Siril-Skript, Prozessausführung und Auswertung
// ---------------------------------------------------------------------------

/// Legt die Arbeitskopie an und liefert ihren Namen. Siril beachtet die EXIF-Drehung nicht (geprüft mit 1.4.4): Ein um
/// 180° gedrehtes Bild bekäme still eine verdrehte Lösung. Solche Bilder kommen deshalb fertig gedreht hinein.
fn copy_for_siril(image: &Path, is_fits: bool, work: &Path) -> Result<String, SolveError> {
    let failed = |err: String| SolveError::Read(format!("Bild {} nicht kopierbar: {err}", image.display()));
    if !is_fits {
        let (decoder, orientation) = raster_decoder(image)?;
        if orientation != Orientation::NoTransforms {
            let upright = match decode_upright(decoder, orientation, image)? {
                // PNG kennt keine Gleitkommawerte, 16 Bit genügen für die Sternsuche.
                float @ (DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_)) => {
                    DynamicImage::ImageRgb16(float.into_rgb16())
                }
                other => other,
            };
            let name = "bild.png".to_owned();
            upright.save(work.join(&name)).map_err(|err| failed(err.to_string()))?;
            return Ok(name);
        }
    }
    let name = siril_copy_name(image, is_fits);
    fs::copy(image, work.join(&name)).map_err(|err| failed(err.to_string()))?;
    Ok(name)
}

fn siril_copy_name(image: &Path, is_fits: bool) -> String {
    // Am Inhalt erkannt, aber mit fremder Endung: Siril geht nach der Endung.
    if is_fits && !is_fits_extension(image) {
        return "bild.fit".to_owned();
    }
    let ext = image
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| if is_fits { "fit".into() } else { "jpg".into() });
    format!("bild.{ext}")
}

fn siril_pixelsize_um(scale_arcsec_px: f64) -> f64 {
    scale_arcsec_px * SIRIL_FOCAL_MM / ARCSEC_PER_RAD_UM_MM
}

fn format_ra_hms(ra_deg: f64) -> String {
    let total_secs = ((wrap_degrees(ra_deg) * 240.0).round() as u64) % 86_400;
    let hours = total_secs / 3600;
    let minutes = (total_secs % 3600) / 60;
    let seconds = total_secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

fn format_dec_dms(dec_deg: f64) -> String {
    let clamped = dec_deg.clamp(-90.0, 90.0);
    let total_arcsecs = ((clamped.abs() * 3600.0).round() as u64).min(90 * 3600);
    let sign = if clamped < 0.0 && total_arcsecs > 0 { '-' } else { '+' };
    let degrees = total_arcsecs / 3600;
    let minutes = (total_arcsecs % 3600) / 60;
    let seconds = total_arcsecs % 60;
    format!("{sign}{degrees:02}:{minutes:02}:{seconds:02}")
}

fn build_siril_script(image_name: &str, center: (f64, f64), scale_arcsec_px: f64) -> String {
    let ra = format_ra_hms(center.0);
    let dec = format_dec_dms(center.1);
    let pixelsize = siril_pixelsize_um(scale_arcsec_px);
    format!(
        "requires 1.4.0\n\
         load {image_name}\n\
         platesolve {ra} {dec} -focal=160 -pixelsize={pixelsize:.4} -noflip -catalog=localgaia\n\
         save geloest\n\
         close\n"
    )
}

fn run_siril_cli(
    siril_cli: &Path,
    siril_ini: Option<&Path>,
    work: &Path,
    script_path: &Path,
    timeout: Duration,
) -> Result<String, SolveError> {
    let mut cmd = Command::new(siril_cli);
    cmd.arg("-o");
    if let Some(ini) = siril_ini {
        cmd.arg("-i").arg(ini);
    }
    cmd.arg("-d")
        .arg(work)
        .arg("-s")
        .arg(script_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|err| {
        SolveError::Siril(format!("siril-cli konnte nicht gestartet werden ({}): {err}", siril_cli.display()))
    })?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_thread = std::thread::spawn(move || read_pipe(stdout));
    let err_thread = std::thread::spawn(move || read_pipe(stderr));

    let started = Instant::now();
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if started.elapsed() >= timeout {
                    timed_out = true;
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_thread.join();
                let _ = err_thread.join();
                return Err(SolveError::Siril(format!("Warten auf siril-cli fehlgeschlagen: {err}")));
            }
        }
    }

    let stdout_text = out_thread.join().unwrap_or_default();
    let stderr_text = err_thread.join().unwrap_or_default();
    let combined = combine_output(&stdout_text, &stderr_text);

    if timed_out {
        return Err(SolveError::Siril(format_siril_failure(
            &format!("Zeitüberschreitung nach {:.1} s", timeout.as_secs_f64()),
            &combined,
        )));
    }
    Ok(combined)
}

fn read_pipe<R: Read>(pipe: Option<R>) -> String {
    let Some(mut pipe) = pipe else {
        return String::new();
    };
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let slice = &chunk[..n];
                if kept.len() + n <= MAX_SIRIL_OUTPUT_BYTES {
                    kept.extend_from_slice(slice);
                } else if n >= MAX_SIRIL_OUTPUT_BYTES {
                    kept.clear();
                    kept.extend_from_slice(&slice[n - MAX_SIRIL_OUTPUT_BYTES..]);
                } else {
                    let drop_len = kept.len() + n - MAX_SIRIL_OUTPUT_BYTES;
                    kept.drain(..drop_len);
                    kept.extend_from_slice(slice);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

fn combine_output(stdout: &str, stderr: &str) -> String {
    match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
        (true, true) => String::new(),
        (false, true) => stdout.to_string(),
        (true, false) => stderr.to_string(),
        (false, false) => format!("{stdout}\n{stderr}"),
    }
}

fn find_siril_output_fits(work: &Path) -> Option<PathBuf> {
    SIRIL_OUTPUT_CANDIDATES.iter().map(|name| work.join(name)).find(|path| path.is_file())
}

fn parse_siril_result(
    work: &Path,
    expected_size: (u32, u32),
    is_fits: bool,
    output: &str,
) -> Result<(Wcs, Option<usize>), SolveError> {
    let Some(solved_path) = find_siril_output_fits(work) else {
        return Err(SolveError::Siril(format_siril_failure("keine Lösungsdatei geloest.fit erzeugt", output)));
    };
    let header = Header::read_from_path(&solved_path)
        .map_err(|err| SolveError::Siril(format!("geloest.fit nicht lesbar: {err}")))?;
    let mut layout = Layout::from_header(&header)
        .map_err(|err| SolveError::Siril(format!("geloest.fit hat ungültiges Layout: {err}")))?;
    if !is_fits {
        // Aus PNG und TIFF schreibt Siril `ROWORDER = TOP-DOWN`, legt die Zeilen aber wie bei JPG von unten nach oben
        // ab (gemessen mit 1.4.4). Wer das glaubt, spiegelt die Lösung.
        layout.row_order = RowOrder::BottomUp;
    }
    if (layout.width, layout.height) != expected_size {
        return Err(SolveError::Siril(format!(
            "Maße der Lösung ({}x{}) passen nicht zum Originalbild ({}x{})",
            layout.width, layout.height, expected_size.0, expected_size.1
        )));
    }
    let wcs = Wcs::from_header(&header, &layout).ok_or_else(|| {
        SolveError::Siril(format_siril_failure("geloest.fit enthält keine gültige WCS-Lösung", output))
    })?;
    Ok((ensure_bottom_up(wcs), parse_siril_matched_stars(output)))
}

fn format_siril_failure(reason: &str, output: &str) -> String {
    let tail: Vec<&str> = output.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    if tail.is_empty() {
        return reason.to_string();
    }
    let start = tail.len().saturating_sub(SIRIL_TAIL_LINES);
    format!("{reason}\n{}", tail[start..].join("\n"))
}

fn parse_siril_matched_stars(output: &str) -> Option<usize> {
    let mut found = None;
    for raw_line in output.lines() {
        let line = strip_siril_prefix(raw_line);
        let lower = line.to_lowercase();
        if let Some(n) = number_before_keyword(&lower, "pair match")
            .or_else(|| number_before_keyword(&lower, "matched star"))
            .or_else(|| number_before_keyword(&lower, "stars matched"))
            .or_else(|| number_after_matched(&lower))
            .or_else(|| parse_german_pair_match(&lower))
        {
            found = Some(n);
        }
    }
    found
}

fn strip_siril_prefix(line: &str) -> &str {
    let trimmed = line.trim();
    let bytes = trimmed.as_bytes();
    // Zeitstempel wie "20:17:50: ..." abschneiden, damit keine Uhrzeit als Sternzahl gelesen wird.
    if bytes.len() >= 9
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b':'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
        && bytes[5] == b':'
        && bytes[6].is_ascii_digit()
        && bytes[7].is_ascii_digit()
        && bytes[8] == b':'
    {
        return trimmed[9..].trim_start();
    }
    if let Some(rest) = trimmed.strip_prefix("log:") {
        return rest.trim_start();
    }
    trimmed
}

fn number_before_keyword(lower: &str, keyword: &str) -> Option<usize> {
    let idx = lower.find(keyword)?;
    let token = lower[..idx].split_whitespace().last()?;
    token.trim_matches(['(', '[', ':', ',']).parse::<usize>().ok().filter(|&n| n > 0)
}

fn number_after_matched(lower: &str) -> Option<usize> {
    if !(lower.contains("star") || lower.contains("stern")) {
        return None;
    }
    let idx = lower.find("matched ")?;
    let token = lower[idx + "matched ".len()..].split_whitespace().next()?;
    token.trim_matches(['(', '[', ':', ',', '.']).parse::<usize>().ok().filter(|&n| n > 0)
}

fn parse_german_pair_match(lower: &str) -> Option<usize> {
    if lower.contains("paar")
        && (lower.contains("übereinstimmung")
            || lower.contains("uebereinstimmung")
            || lower.contains("treffer")
            || lower.contains("zugeordnet")
            || lower.contains("passend"))
    {
        return number_before_keyword(lower, "paar").or_else(|| {
            lower.split_whitespace().find_map(|tok| tok.parse::<usize>().ok().filter(|&n| n > 0))
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wcs::separation_deg;

    fn sample_seiza_wcs_with_sip(flipped: bool) -> SeizaWcs {
        // Asymmetrisches crpix und Ordnung-3-SIP mit allen geraden und ungeraden q-Termen in A und B.
        let mut wcs =
            SeizaWcs::from_center_scale_rotation((314.75, 44.37), (523.25, 312.75), 2.15, 33.5, flipped);
        let forward_terms = SeizaSip::forward_terms(3);
        assert_eq!(forward_terms, vec![(0, 2), (0, 3), (1, 1), (1, 2), (2, 0), (2, 1), (3, 0)]);
        wcs.sip = Some(SeizaSip {
            order: 3,
            a: vec![2.3e-7, -1.7e-10, -4.1e-7, 2.9e-10, 3.5e-7, -1.9e-10, -2.1e-10],
            b: vec![-3.1e-7, 2.4e-10, 1.8e-7, -1.5e-10, 2.7e-7, -2.2e-10, 1.3e-10],
            ap: Vec::new(),
            bp: Vec::new(),
        });
        wcs
    }

    #[test]
    fn converts_seiza_wcs_with_sip_for_raster_and_fits() {
        let (width, height) = (1200u32, 900u32);
        for flipped in [false, true] {
            let seiza_wcs = sample_seiza_wcs_with_sip(flipped);

            // 1. Rasterbild (Zeile 0 oben im Puffer): Bildpunkt (col, row) entspricht seiza (col - 0.5, row - 0.5).
            let raster_wcs = seiza_wcs_to_ours(&seiza_wcs, width, height, true);
            assert!(!raster_wcs.top_down);
            assert!(raster_wcs.sip.is_some());

            // 2. FITS-Bild (BOTTOM-UP, Zeile 0 unten im Puffer): Bildpunkt (col, row) entspricht
            //    seiza (col - 0.5, height - 0.5 - row).
            let fits_wcs = seiza_wcs_to_ours(&seiza_wcs, width, height, false);
            assert!(!fits_wcs.top_down);
            assert!(fits_wcs.sip.is_some());

            for gy in 0..=8 {
                for gx in 0..=8 {
                    let col = f64::from(width) * f64::from(gx) / 8.0;
                    let row = f64::from(height) * f64::from(gy) / 8.0;

                    let expected_raster = seiza_wcs.pixel_to_world(col - 0.5, row - 0.5);
                    let actual_raster = raster_wcs.image_to_sky(col, row);
                    let diff_raster = separation_deg(expected_raster, actual_raster);
                    assert!(
                        diff_raster < 1e-6,
                        "Raster (flipped={flipped}) bei ({col}, {row}): {diff_raster} deg"
                    );

                    let (back_col, back_row) =
                        raster_wcs.sky_to_image(expected_raster.0, expected_raster.1).unwrap();
                    assert!((back_col - col).hypot(back_row - row) < 1e-4);

                    let expected_fits = seiza_wcs.pixel_to_world(col - 0.5, f64::from(height) - 0.5 - row);
                    let actual_fits = fits_wcs.image_to_sky(col, row);
                    let diff_fits = separation_deg(expected_fits, actual_fits);
                    assert!(
                        diff_fits < 1e-6,
                        "FITS (flipped={flipped}) bei ({col}, {row}): {diff_fits} deg"
                    );
                }
            }

            // Pixelmitten-Stichprobe: Rasterpixel (c=0, r=0) hat Bildpunkt (0.5, 0.5) und seiza (0, 0).
            assert!(separation_deg(seiza_wcs.pixel_to_world(0.0, 0.0), raster_wcs.image_to_sky(0.5, 0.5)) < 1e-9);
            // FITS-Bottom-Up: unterste linke Pixelmitte ist seiza (0, 0) und Bildpunkt (0.5, H - 0.5).
            assert!(
                separation_deg(
                    seiza_wcs.pixel_to_world(0.0, 0.0),
                    fits_wcs.image_to_sky(0.5, f64::from(height) - 0.5),
                ) < 1e-9
            );
        }
    }

    #[test]
    fn ensure_bottom_up_preserves_sky_positions_with_sip() {
        let seiza_wcs = sample_seiza_wcs_with_sip(false);
        let top_down_wcs = Wcs {
            width: 1200,
            height: 900,
            crval: [seiza_wcs.crval.0, seiza_wcs.crval.1],
            crpix: [seiza_wcs.crpix.0 + 1.0, seiza_wcs.crpix.1 + 1.0],
            cd: seiza_wcs.cd,
            sip: convert_seiza_sip(seiza_wcs.sip.as_ref().unwrap(), false),
            top_down: true,
        };
        let normalized = ensure_bottom_up(top_down_wcs.clone());
        assert!(!normalized.top_down);
        for (col, row) in [(0.0, 0.0), (123.5, 456.5), (1200.0, 900.0), (600.0, 10.0)] {
            assert!(separation_deg(top_down_wcs.image_to_sky(col, row), normalized.image_to_sky(col, row)) < 1e-9);
        }
    }

    #[test]
    fn siril_script_formats_sexagesimal_and_pixelsize() {
        assert_eq!(format_ra_hms(314.75), "20:59:00");
        assert_eq!(format_ra_hms(0.0), "00:00:00");
        // Rundung über 60 Sekunden und über 24 Stunden.
        assert_eq!(format_ra_hms(59.6 / 240.0), "00:01:00");
        assert_eq!(format_ra_hms(15.0 - 0.4 / 240.0), "01:00:00");
        assert_eq!(format_ra_hms(360.0 - 0.2 / 240.0), "00:00:00");

        assert_eq!(format_dec_dms(-5.5), "-05:30:00");
        assert_eq!(format_dec_dms(44.37), "+44:22:12");
        assert_eq!(format_dec_dms(0.0), "+00:00:00");
        assert_eq!(format_dec_dms(-0.00001), "+00:00:00");
        // Rundung über 60 Bogensekunden und 60 Bogenminuten.
        assert_eq!(format_dec_dms(10.0 + 59.6 / 3600.0), "+10:01:00");
        assert_eq!(format_dec_dms(-10.0 - 3599.6 / 3600.0), "-11:00:00");

        assert!((siril_pixelsize_um(1.84) - 1.4273).abs() < 1e-4);
        assert!((siril_pixelsize_um(3.68) - 2.8546).abs() < 1e-4);

        let script = build_siril_script("bild.jpg", (314.75, -5.5), 1.84);
        assert!(script.contains("requires 1.4.0\n"));
        assert!(script.contains("load bild.jpg\n"));
        assert!(script.contains("platesolve 20:59:00 -05:30:00 -focal=160 -pixelsize=1.4273 -noflip -catalog=localgaia\n"));
        assert!(script.contains("save geloest\n"));
        assert!(script.contains("close\n"));

        let script_coarse = build_siril_script("bild.jpg", (314.75, 44.37), 3.68);
        assert!(script_coarse.contains("-pixelsize=2.8546"));
    }

    #[test]
    fn siril_output_without_solution_file_returns_error_with_log() {
        let dir = tempfile::tempdir().unwrap();
        let output = "\
20:17:49: Findstar: processing for channel 1...\n\
20:17:50: Catalog localgaia size: 843 objects\n\
20:17:50: There are not enough stars picked in the image.\n\
20:17:50: Script execution failed.\n";

        let err = parse_siril_result(dir.path(), (2160, 3840), false, output).unwrap_err();
        match err {
            SolveError::Siril(msg) => {
                assert!(msg.contains("geloest.fit"), "{msg}");
                assert!(msg.contains("There are not enough stars picked in the image."), "{msg}");
                assert!(msg.contains("Script execution failed."), "{msg}");
            }
            other => panic!("Unerwarteter Fehler: {other:?}"),
        }
    }

    #[test]
    fn parses_siril_matched_stars_and_validates_solution_dimensions() {
        let ok_log = "\
19:39:36: Found 3066 Gaussian profile stars in image, channel #1 (FWHM 4.02)\n\
20:17:50: Catalog localgaia size: 843 objects\n\
20:17:50: 82 pair matches.\n\
20:17:50: Inliers: 0.912\n";
        assert_eq!(parse_siril_matched_stars(ok_log), Some(82));
        assert_eq!(parse_siril_matched_stars("19:39:36: Found 3066 Gaussian profile stars\n"), None);
        assert_eq!(parse_siril_matched_stars("20:17:50: 47 Paar-Übereinstimmungen.\n"), Some(47));

        let dir = tempfile::tempdir().unwrap();
        let mut header_text = String::new();
        for card in [
            "SIMPLE  =                    T",
            "BITPIX  =                  -32",
            "NAXIS   =                    2",
            "NAXIS1  =                  200",
            "NAXIS2  =                  150",
            "CTYPE1  = 'RA---TAN'",
            "CTYPE2  = 'DEC--TAN'",
            "CRVAL1  =               314.75",
            "CRVAL2  =                44.37",
            "CRPIX1  =                100.5",
            "CRPIX2  =                 75.5",
            "CD1_1   =               -0.001",
            "CD1_2   =                  0.0",
            "CD2_1   =                  0.0",
            "CD2_2   =                0.001",
            // Steht bei PNG und TIFF fälschlich so im Kopf.
            "ROWORDER= 'TOP-DOWN'",
            "END",
        ] {
            header_text.push_str(&format!("{card:<80}"));
        }
        fs::write(dir.path().join("geloest.fit"), format!("{header_text:<2880}").as_bytes()).unwrap();

        let (wcs, matched) = parse_siril_result(dir.path(), (200, 150), false, ok_log).unwrap();
        assert_eq!((wcs.width, wcs.height), (200, 150));
        assert!(!wcs.top_down);
        assert!(wcs.cd[1][1] > 0.0, "gespiegelt: {:?}", wcs.cd);
        let (from_fits, _) = parse_siril_result(dir.path(), (200, 150), true, ok_log).unwrap();
        assert!(from_fits.cd[1][1] < 0.0, "FITS nennt seine Zeilenfolge selbst: {:?}", from_fits.cd);
        assert_eq!(matched, Some(82));

        let mismatch = parse_siril_result(dir.path(), (400, 150), false, ok_log).unwrap_err();
        assert!(matches!(mismatch, SolveError::Siril(_)));
    }

    #[test]
    fn siril_gets_rotated_float_tiff_as_png() {
        use image::ImageEncoder;
        let dir = tempfile::tempdir().unwrap();
        // 4 × 2, oben links hell
        let mut pixels = image::Rgb32FImage::new(4, 2);
        pixels.put_pixel(0, 0, image::Rgb([1.0, 0.5, 0.0]));
        let source = dir.path().join("stack.tif");
        let mut file = std::io::Cursor::new(Vec::new());
        let bytes: Vec<u8> = pixels.as_raw().iter().flat_map(|v| v.to_ne_bytes()).collect();
        image::codecs::tiff::TiffEncoder::new(&mut file)
            .write_image(&bytes, 4, 2, image::ExtendedColorType::Rgb32F)
            .unwrap();
        fs::write(&source, with_tiff_orientation(file.into_inner(), 3)).unwrap();

        let name = copy_for_siril(&source, false, dir.path()).unwrap();
        assert_eq!(name, "bild.png");
        let copy = image::open(dir.path().join(name)).unwrap().into_rgb16();
        assert_eq!(copy.dimensions(), (4, 2));
        // Um 180° gedreht liegt der helle Punkt unten rechts.
        assert_eq!(copy.get_pixel(3, 1).0, [65535, 32768, 0]);
        assert_eq!(copy.get_pixel(0, 0).0, [0, 0, 0]);
    }

    /// Hängt ein neues Verzeichnis mit dem Feld `Orientation` ans Ende eines kleinen TIFF (Little Endian).
    fn with_tiff_orientation(mut tiff: Vec<u8>, code: u16) -> Vec<u8> {
        assert_eq!(&tiff[..4], b"II\x2A\x00");
        let at = u32::from_le_bytes(tiff[4..8].try_into().unwrap()) as usize;
        let count = usize::from(u16::from_le_bytes(tiff[at..at + 2].try_into().unwrap()));
        let mut entries: Vec<[u8; 12]> =
            tiff[at + 2..at + 2 + count * 12].chunks_exact(12).map(|c| c.try_into().unwrap()).collect();
        let mut entry = [0u8; 12];
        entry[..2].copy_from_slice(&0x0112u16.to_le_bytes());
        entry[2..4].copy_from_slice(&3u16.to_le_bytes());
        entry[4..8].copy_from_slice(&1u32.to_le_bytes());
        entry[8..10].copy_from_slice(&code.to_le_bytes());
        entries.push(entry);
        entries.sort_by_key(|e| u16::from_le_bytes([e[0], e[1]]));
        if tiff.len() % 2 == 1 {
            tiff.push(0);
        }
        let start = u32::try_from(tiff.len()).unwrap();
        tiff[4..8].copy_from_slice(&start.to_le_bytes());
        tiff.extend(u16::try_from(entries.len()).unwrap().to_le_bytes());
        tiff.extend(entries.concat());
        tiff.extend([0; 4]);
        tiff
    }

    #[test]
    fn siril_gets_fits_with_foreign_extension_as_fit() {
        assert_eq!(siril_copy_name(Path::new("stack.dat"), true), "bild.fit");
        assert_eq!(siril_copy_name(Path::new("stack.FITS"), true), "bild.fits");
        assert_eq!(siril_copy_name(Path::new("foto.JPG"), false), "bild.jpg");
    }

    #[test]
    fn siril_gets_rotated_photos_upright_and_others_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        // 40 × 20, die linke Hälfte hell
        let pixels = GrayImage::from_fn(40, 20, |x, _| image::Luma([if x < 20 { 250 } else { 5 }]));
        let mut plain = Vec::new();
        pixels.write_to(&mut std::io::Cursor::new(&mut plain), image::ImageFormat::Jpeg).unwrap();
        let with_exif = |code: u8| {
            let mut exif = b"\xFF\xE1\x00\x22Exif\0\0MM\x00\x2A\x00\x00\x00\x08\x00\x01\x01\x12\x00\x03\x00\x00\x00\x01\x00".to_vec();
            exif.extend([code, 0, 0, 0, 0, 0, 0]);
            [&plain[..2], &exif, &plain[2..]].concat()
        };
        let copy = |code: Option<u8>| {
            let source = dir.path().join("foto.jpg");
            fs::write(&source, code.map_or_else(|| plain.clone(), with_exif)).unwrap();
            let name = copy_for_siril(&source, false, dir.path()).unwrap();
            let unchanged = fs::read(dir.path().join(&name)).unwrap() == fs::read(&source).unwrap();
            (image::open(dir.path().join(name)).unwrap().into_luma8(), unchanged)
        };

        assert!(copy(None).1);
        assert!(copy(Some(1)).1);

        let (half_turn, unchanged) = copy(Some(3));
        assert!(!unchanged);
        assert_eq!(half_turn.dimensions(), (40, 20));
        assert!(half_turn.get_pixel(35, 10)[0] > 200 && half_turn.get_pixel(5, 10)[0] < 60);

        // Drehung um 90° im Uhrzeigersinn: links wird oben.
        let (quarter_turn, _) = copy(Some(6));
        assert_eq!(quarter_turn.dimensions(), (20, 40));
        assert!(quarter_turn.get_pixel(10, 5)[0] > 200 && quarter_turn.get_pixel(10, 35)[0] < 60);
    }

    #[test]
    fn solve_with_seiza_respects_cancellation_and_missing_image() {
        let dir = tempfile::tempdir().unwrap();
        let hint = SolveHint { center: (314.75, 44.37), radius_deg: 2.0, scales_arcsec: vec![1.84] };

        let cancelled = AtomicBool::new(true);
        let err = solve_with_seiza(&dir.path().join("fehlt.jpg"), dir.path(), &hint, &cancelled).unwrap_err();
        assert!(matches!(err, SolveError::Cancelled));

        let active = AtomicBool::new(false);
        let err = solve_with_seiza(&dir.path().join("fehlt.jpg"), dir.path(), &hint, &active).unwrap_err();
        assert!(matches!(err, SolveError::Read(_)));
    }
}
