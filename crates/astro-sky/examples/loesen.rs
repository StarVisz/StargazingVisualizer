//! Kleines Prüfprogramm für Plate Solving mit `seiza` und wahlweise `siril-cli`.
//!
//! Aufruf:
//!   cargo run --release -p astro-sky --example loesen -- \
//!     <Bild> <Katalogordner> <RA Grad> <Dec Grad> <Maßstab …> [--siril <Pfad zu siril-cli>]

use astro_sky::solve::{SolveHint, SolveMethod, Solved, solve_with_seiza, solve_with_siril};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

const DEFAULT_RADIUS_DEG: f64 = 3.0;
const SIRIL_TIMEOUT: Duration = Duration::from_secs(120);

struct Args {
    image: PathBuf,
    catalogs: PathBuf,
    hint: SolveHint,
    siril_cli: Option<PathBuf>,
    siril_config: Option<PathBuf>,
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("{msg}");
            eprintln!(
                "Aufruf: loesen <Bild> <Katalogordner> <RA Grad> <Dec Grad> <Maßstab …> \
                 [--siril <Pfad zu siril-cli>] [--siril-config <Pfad zu siril.ini>] [--radius <Grad>]"
            );
            return ExitCode::FAILURE;
        }
    };

    let mut any_ok = false;
    let cancel = AtomicBool::new(false);
    match solve_with_seiza(&args.image, &args.catalogs, &args.hint, &cancel) {
        Ok(solved) => {
            print_solved(&solved);
            any_ok = true;
        }
        Err(err) => eprintln!("seiza fehlgeschlagen: {err}"),
    }

    if let Some(siril_cli) = &args.siril_cli {
        let siril_config = args.siril_config.or_else(default_siril_config);
        match tempfile::tempdir() {
            Ok(work) => {
                match solve_with_siril(
                    &args.image,
                    siril_cli,
                    siril_config.as_deref(),
                    &args.hint,
                    work.path(),
                    SIRIL_TIMEOUT,
                ) {
                    Ok(solved) => {
                        if any_ok {
                            println!();
                        }
                        print_solved(&solved);
                        any_ok = true;
                    }
                    Err(err) => eprintln!("Siril fehlgeschlagen: {err}"),
                }
            }
            Err(err) => eprintln!("Temporärer Ordner für Siril nicht anlegbar: {err}"),
        }
    }

    if any_ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn parse_args() -> Result<Args, String> {
    let mut positional: Vec<String> = Vec::new();
    let mut siril_cli: Option<PathBuf> = None;
    let mut siril_config: Option<PathBuf> = None;
    let mut radius_deg = DEFAULT_RADIUS_DEG;

    let mut iter = env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--siril" => {
                let value = iter.next().ok_or_else(|| "Pfad nach --siril fehlt".to_string())?;
                siril_cli = Some(PathBuf::from(value));
            }
            "--siril-config" => {
                let value = iter.next().ok_or_else(|| "Pfad nach --siril-config fehlt".to_string())?;
                siril_config = Some(PathBuf::from(value));
            }
            "--radius" => {
                let value = iter.next().ok_or_else(|| "Wert nach --radius fehlt".to_string())?;
                radius_deg =
                    value.parse::<f64>().map_err(|_| format!("Ungültiger Suchradius: {value}"))?;
            }
            "-h" | "--help" => return Err("Hilfe angefordert".to_string()),
            other if other.starts_with("--") => return Err(format!("Unbekannte Option: {other}")),
            _ => positional.push(arg),
        }
    }

    if positional.len() < 5 {
        return Err("Zu wenige Argumente (erwartet: <Bild> <Katalogordner> <RA> <Dec> <Maßstab …>)".into());
    }

    let image = PathBuf::from(&positional[0]);
    let catalogs = PathBuf::from(&positional[1]);
    let ra: f64 = positional[2].parse().map_err(|_| format!("Ungültige RA (Grad): {}", positional[2]))?;
    let dec: f64 = positional[3].parse().map_err(|_| format!("Ungültige Dec (Grad): {}", positional[3]))?;
    let mut scales_arcsec = Vec::with_capacity(positional.len() - 4);
    for raw in &positional[4..] {
        let scale: f64 = raw.parse().map_err(|_| format!("Ungültiger Maßstab (″/px): {raw}"))?;
        scales_arcsec.push(scale);
    }

    Ok(Args {
        image,
        catalogs,
        hint: SolveHint { center: (ra, dec), radius_deg, scales_arcsec },
        siril_cli,
        siril_config,
    })
}

fn default_siril_config() -> Option<PathBuf> {
    ["LOCALAPPDATA", "APPDATA"].into_iter().find_map(|var| {
        let path = PathBuf::from(env::var_os(var)?).join("siril").join("siril.ini");
        path.is_file().then_some(path)
    })
}

fn print_solved(solved: &Solved) {
    let method = match solved.method {
        SolveMethod::Seiza => "seiza",
        SolveMethod::Siril => "siril",
    };
    let stars = match solved.matched_stars {
        Some(n) => n.to_string(),
        None => "unbekannt".to_string(),
    };
    let (ra, dec) = solved.wcs.center();
    let scale = solved.wcs.scale_arcsec();
    let (field_w, field_h) = solved.wcs.field_deg();
    let north = solved.wcs.north_angle_deg();

    println!("Methode:    {method}");
    println!("Dauer:      {:.2} s", solved.duration.as_secs_f64());
    println!("Sterne:     {stars}");
    println!("Bildmitte:  {}, {}", format_ra(ra), format_dec(dec));
    println!("Maßstab:    {scale:.3}″/px");
    println!("Bildfeld:   {field_w:.2}° × {field_h:.2}°");
    println!("Nordwinkel: {north:+.1}°");
}

fn format_ra(ra_deg: f64) -> String {
    let wrapped = ra_deg.rem_euclid(360.0);
    let wrapped = if wrapped >= 360.0 { 0.0 } else { wrapped };
    let total_tenths = ((wrapped * 2400.0).round() as u64) % 864_000;
    let hours = total_tenths / 36_000;
    let minutes = (total_tenths % 36_000) / 600;
    let secs = (total_tenths % 600) as f64 / 10.0;
    format!("{hours:02}h {minutes:02}m {secs:04.1}s")
}

fn format_dec(dec_deg: f64) -> String {
    let clamped = dec_deg.clamp(-90.0, 90.0);
    let total_tenths = ((clamped.abs() * 36_000.0).round() as u64).min(90 * 36_000);
    let sign = if clamped < 0.0 && total_tenths > 0 { '-' } else { '+' };
    let degrees = total_tenths / 36_000;
    let minutes = (total_tenths % 36_000) / 600;
    let secs = (total_tenths % 600) as f64 / 10.0;
    format!("{sign}{degrees:02}° {minutes:02}′ {secs:04.1}″")
}
