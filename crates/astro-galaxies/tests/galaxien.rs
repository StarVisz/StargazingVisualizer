use astro_galaxies::{FORMAT_VERSION, Galaxy, GalaxyCatalog, GalaxyError, NedLvsBuilder};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::Instant;

const BLOCK_SIZE: usize = 2880;
const CARD_SIZE: usize = 80;
const ROW_WIDTH: usize = 135;

#[derive(Clone)]
struct SyntheticRow {
    name: String,
    ra: f64,
    dec: f64,
    kind: String,
    z: f32,
    z_unc: f32,
    z_tech: String,
    dist_mpc: f32,
    diam: f32,
    diam_ba: f32,
    diam_pa: f32,
    mag_ks: f32,
}

impl SyntheticRow {
    fn minimal(name: &str, ra: f64, dec: f64) -> Self {
        Self {
            name: name.to_owned(),
            ra,
            dec,
            kind: "G".to_owned(),
            z: 0.05,
            z_unc: 0.0001,
            z_tech: "SPEC".to_owned(),
            dist_mpc: 215.0,
            diam: 32.5,
            diam_ba: 0.65,
            diam_pa: 120.0,
            mag_ks: 12.4,
        }
    }
}

fn push_card(out: &mut Vec<u8>, text: &str) {
    let mut card = [b' '; CARD_SIZE];
    let bytes = text.as_bytes();
    assert!(bytes.len() <= CARD_SIZE, "FITS-Karte zu lang: {text}");
    card[..bytes.len()].copy_from_slice(bytes);
    out.extend_from_slice(&card);
}

fn pad_block(out: &mut Vec<u8>, fill: u8) {
    let rem = out.len() % BLOCK_SIZE;
    if rem != 0 {
        out.resize(out.len() + (BLOCK_SIZE - rem), fill);
    }
}

fn push_fixed_ascii(out: &mut Vec<u8>, text: &str, width: usize) {
    let bytes = text.as_bytes();
    let copy_len = bytes.len().min(width);
    out.extend_from_slice(&bytes[..copy_len]);
    out.resize(out.len() + (width - copy_len), b' ');
}

/// Erzeugt Primär-HDU (`NAXIS = 0`) + BINTABLE-Kopf mit den 12 NED-LVS-Spalten sowie zusätzlichen Spalten
/// aller übrigen unterstützten Formate (`L`, `B`, `I`, `J`, `K`, `2E`, `10A`, `2D` und `TNULLn`) davor,
/// dazwischen und danach.
fn build_fits_headers(row_count: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(3 * BLOCK_SIZE);

    // Primär-HDU (1 Block = 2880 Bytes)
    push_card(&mut out, "SIMPLE  =                    T");
    push_card(&mut out, "BITPIX  =                    8");
    push_card(&mut out, "NAXIS   =                    0");
    push_card(&mut out, "EXTEND  =                    T");
    push_card(&mut out, "END");
    pad_block(&mut out, b' ');

    // BINTABLE-Erweiterung (21 Spalten -> mehr als ein 2880-Byte-Block)
    push_card(&mut out, "XTENSION= 'BINTABLE'");
    push_card(&mut out, "BITPIX  =                    8");
    push_card(&mut out, "NAXIS   =                    2");
    push_card(&mut out, &format!("NAXIS1  = {ROW_WIDTH:>20}"));
    push_card(&mut out, &format!("NAXIS2  = {row_count:>20}"));
    push_card(&mut out, "PCOUNT  =                    0");
    push_card(&mut out, "GCOUNT  =                    1");
    push_card(&mut out, "TFIELDS =                   21");

    let columns: [(&str, &str, Option<i64>); 21] = [
        ("flag_pre", "L", None),
        ("byte_pre", "B", Some(255)),
        ("objname", "30A", None),
        ("ra", "D", None),
        ("dec", "D", None),
        ("objtype", "6A", None),
        ("short_mid", "I", Some(-32768)),
        ("z", "E", None),
        ("z_unc", "E", None),
        ("z_tech", "4A", None),
        ("vec_mid", "2E", None),
        ("int_mid", "J", Some(-2_147_483_648)),
        ("DistMpc", "E", None),
        ("text_mid", "10A", None),
        ("Diam", "E", None),
        ("Diam_ba", "E", None),
        ("Diam_pa", "E", None),
        ("bigint_mid", "K", Some(-9999)),
        ("m_Ks", "E", None),
        ("flag_post", "L", None),
        ("dbl_post", "2D", None),
    ];

    for (idx, (ttype, tform, tnull)) in columns.iter().enumerate() {
        let num = idx + 1;
        let ttype_key = format!("TTYPE{num}");
        let tform_key = format!("TFORM{num}");
        push_card(&mut out, &format!("{ttype_key:<8}= '{ttype}'"));
        push_card(&mut out, &format!("{tform_key:<8}= '{tform}'"));
        if let Some(null_val) = tnull {
            let tnull_key = format!("TNULL{num}");
            push_card(&mut out, &format!("{tnull_key:<8}= {null_val:>20}"));
        }
    }
    push_card(&mut out, "END");
    pad_block(&mut out, b' ');
    out
}

fn append_row(out: &mut Vec<u8>, row: &SyntheticRow) {
    let start = out.len();
    // 1: flag_pre (L)
    out.push(b'T');
    // 2: byte_pre (B)
    out.push(42u8);
    // 3: objname (30A)
    push_fixed_ascii(out, &row.name, 30);
    // 4: ra (D)
    out.extend_from_slice(&row.ra.to_be_bytes());
    // 5: dec (D)
    out.extend_from_slice(&row.dec.to_be_bytes());
    // 6: objtype (6A)
    push_fixed_ascii(out, &row.kind, 6);
    // 7: short_mid (I)
    out.extend_from_slice(&(-1234i16).to_be_bytes());
    // 8: z (E)
    out.extend_from_slice(&row.z.to_be_bytes());
    // 9: z_unc (E)
    out.extend_from_slice(&row.z_unc.to_be_bytes());
    // 10: z_tech (4A)
    push_fixed_ascii(out, &row.z_tech, 4);
    // 11: vec_mid (2E)
    out.extend_from_slice(&1.25f32.to_be_bytes());
    out.extend_from_slice(&(-2.5f32).to_be_bytes());
    // 12: int_mid (J)
    out.extend_from_slice(&987_654i32.to_be_bytes());
    // 13: DistMpc (E)
    out.extend_from_slice(&row.dist_mpc.to_be_bytes());
    // 14: text_mid (10A)
    push_fixed_ascii(out, "SKIPPED123", 10);
    // 15: Diam (E)
    out.extend_from_slice(&row.diam.to_be_bytes());
    // 16: Diam_ba (E)
    out.extend_from_slice(&row.diam_ba.to_be_bytes());
    // 17: Diam_pa (E)
    out.extend_from_slice(&row.diam_pa.to_be_bytes());
    // 18: bigint_mid (K)
    out.extend_from_slice(&1_234_567_890_123i64.to_be_bytes());
    // 19: m_Ks (E)
    out.extend_from_slice(&row.mag_ks.to_be_bytes());
    // 20: flag_post (L)
    out.push(b'F');
    // 21: dbl_post (2D)
    out.extend_from_slice(&std::f64::consts::E.to_be_bytes());
    out.extend_from_slice(&std::f64::consts::LN_2.to_be_bytes());

    assert_eq!(out.len() - start, ROW_WIDTH);
}

fn build_fits(rows: &[SyntheticRow]) -> Vec<u8> {
    let mut out = build_fits_headers(rows.len() as u64);
    out.reserve(rows.len() * ROW_WIDTH + BLOCK_SIZE);
    for row in rows {
        append_row(&mut out, row);
    }
    pad_block(&mut out, 0);
    out
}

fn build_catalog_with_chunk_size(
    target: &Path,
    fits: &[u8],
    chunk_size: usize,
) -> astro_galaxies::BuildStats {
    let mut builder = NedLvsBuilder::new(target, "2026-04-24").expect("Builder anlegen");
    assert_eq!(builder.progress(), (0, None));
    for chunk in fits.chunks(chunk_size) {
        builder.push(chunk).expect("Stück einspeisen");
    }
    builder.finish().expect("Bau abschließen")
}

fn part_path(target: &Path) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(".teil");
    PathBuf::from(os)
}

fn next_u64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn next_unit_f64(state: &mut u64) -> f64 {
    // 53 Zufallsbits in [0, 1)
    let bits = next_u64(state) >> 11;
    (bits as f64) / ((1u64 << 53) as f64)
}

fn realistic_name(index: usize) -> String {
    match index % 3 {
        0 => format!("2MASX J{:08}+{:07}", 372_000 + (index % 900_000), 4_238_000 + (index % 900_000)),
        1 => format!(
            "WISEA J{:06}.{:02}+{:06}.{:01}",
            38_300 + (index % 200_000),
            index % 100,
            413_800 + (index % 400_000),
            index % 10
        ),
        _ => format!("MCG +{:02}-{:02}-{:03}", (index / 10_000) % 15, (index / 1_000) % 10, index % 1000),
    }
}

/// Test 1: Stückgrößen 1, 7, 2879, 2880, 568, 100.000 Bytes ergeben dieselben Abfrageergebnisse.
#[test]
fn chunk_sizes_produce_identical_catalogs() {
    let rows = vec![
        SyntheticRow::minimal("MESSIER 110", 10.0919, 41.6854),
        SyntheticRow::minimal("2MASX J00372055+4238419", 9.3356, 42.6450),
        SyntheticRow::minimal("WISEA J003839.38+413812.0", 9.6641, 41.6367),
        SyntheticRow::minimal("MCG +07-02-009", 10.6847, 41.2687),
        SyntheticRow::minimal("MRK 0957", 10.4512, 40.3511),
        SyntheticRow::minimal("WRAP WEST", 359.92, 0.05),
        SyntheticRow::minimal("WRAP EAST", 0.08, -0.05),
        SyntheticRow::minimal("NORTH POLE", 123.45, 89.75),
    ];
    let fits = build_fits(&rows);
    let tmp = tempfile::tempdir().expect("tempdir");

    let mut baseline: Option<(Vec<Galaxy>, Vec<Galaxy>, Vec<Galaxy>)> = None;
    for chunk_size in [1usize, 7, 2879, 2880, 568, 100_000] {
        let db_path = tmp.path().join(format!("chunk_{chunk_size}.db"));
        let stats = build_catalog_with_chunk_size(&db_path, &fits, chunk_size);
        assert_eq!(stats.rows_read, rows.len() as u64);
        assert_eq!(stats.rows_kept, rows.len() as u64);

        let catalog = GalaxyCatalog::open(&db_path).expect("Katalog öffnen");
        assert_eq!(catalog.source_version(), "2026-04-24");
        assert_eq!(catalog.len(), rows.len() as u64);
        assert!(!catalog.is_empty());

        let m31_hits = catalog.cone(10.68, 41.27, 5.0).expect("Kegelsuche M31");
        let wrap_hits = catalog.cone(0.0, 0.0, 1.0).expect("Kegelsuche RA 0");
        let pole_hits = catalog.cone(0.0, 90.0, 1.0).expect("Kegelsuche Pol");
        assert_eq!(m31_hits.len(), 5);
        assert_eq!(wrap_hits.len(), 2);
        assert_eq!(pole_hits.len(), 1);
        let snapshot = (m31_hits, wrap_hits, pole_hits);
        match &baseline {
            None => baseline = Some(snapshot),
            Some(expected) => {
                assert_eq!(&snapshot, expected, "Abweichung bei Stückgröße {chunk_size}");
            }
        }
    }
}

/// Test 2: 20.000 Zeilen mit realistischen Namen -> BuildStats stimmt und <= 130 Bytes je Zeile.
#[test]
fn twenty_thousand_realistic_rows_stay_under_130_bytes_per_row() {
    const COUNT: usize = 20_000;
    let mut rng = 0x5EED_C0DE_1234_5678u64;
    let mut rows = Vec::with_capacity(COUNT);
    for i in 0..COUNT {
        let ra = next_unit_f64(&mut rng) * 360.0;
        let sin_dec = next_unit_f64(&mut rng) * 2.0 - 1.0;
        let dec = sin_dec.asin().to_degrees();
        let z = (next_unit_f64(&mut rng) * 0.20) as f32;
        rows.push(SyntheticRow {
            name: realistic_name(i),
            ra,
            dec,
            kind: if i.is_multiple_of(20) { "GPair".to_owned() } else { "G".to_owned() },
            z,
            z_unc: if i.is_multiple_of(3) { 0.00005 } else { 0.015 },
            z_tech: if i.is_multiple_of(3) { "SPEC".to_owned() } else { "PHOT".to_owned() },
            dist_mpc: z * 4200.0,
            diam: 8.0 + (i % 120) as f32 * 0.5,
            diam_ba: 0.25 + (i % 75) as f32 * 0.01,
            diam_pa: (i % 180) as f32,
            mag_ks: 10.5 + (i % 60) as f32 * 0.08,
        });
    }

    let fits = build_fits(&rows);
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("galaxien_20k.db");

    let stats = build_catalog_with_chunk_size(&db_path, &fits, 64 * 1024);
    let file_len = std::fs::metadata(&db_path).expect("metadata").len();
    assert_eq!(stats.rows_read, COUNT as u64);
    assert_eq!(stats.rows_kept, COUNT as u64);
    assert_eq!(stats.bytes, file_len);

    let bytes_per_row = (stats.bytes as f64) / (stats.rows_kept as f64);
    println!("20.000 Zeilen: {bytes_per_row:.2} Bytes/Zeile ({} Bytes gesamt)", stats.bytes);
    assert!(bytes_per_row <= 130.0, "Datei zu groß: {bytes_per_row:.2} Bytes/Zeile (Ziel <= 130)");

    let catalog = GalaxyCatalog::open(&db_path).expect("öffnen");
    assert_eq!(catalog.len(), COUNT as u64);
}

/// Test 3: Kegelsuche um (10,68°, 41,27°), über RA 0/360, am Nord-/Südpol und ungültige Eingaben.
#[test]
fn cone_search_accuracy_wrap_poles_and_validation() {
    let rows = vec![
        // Umfeld (10.68, 41.27), r = 2.0°
        SyntheticRow::minimal("M31-Out-Far", 180.0, -20.0),
        SyntheticRow::minimal("M31-Edge", 10.68, 39.32),
        SyntheticRow::minimal("M31-Out-Dec", 10.68, 43.32),
        SyntheticRow::minimal("M31-Mid", 12.00, 41.27),
        SyntheticRow::minimal("M31-Out-Ra", 13.50, 41.27),
        SyntheticRow::minimal("M31-Center", 10.68, 41.27),
        SyntheticRow::minimal("M31-Near", 10.68, 41.87),
        // RA 0/360-Übergang bei Dec 10.0°
        SyntheticRow::minimal("Wrap-Out-West", 358.50, 10.0),
        SyntheticRow::minimal("Wrap-A", 359.82, 10.0),
        SyntheticRow::minimal("Wrap-B", 359.95, 10.0),
        SyntheticRow::minimal("Wrap-C", 0.00, 10.0),
        SyntheticRow::minimal("Wrap-D", 0.08, 10.0),
        SyntheticRow::minimal("Wrap-E", 0.28, 10.0),
        SyntheticRow::minimal("Wrap-Out-East", 1.50, 10.0),
        // Nordpol (Mitte 45.0, 89.5, r = 2.0°)
        SyntheticRow::minimal("NPole-Out-Same", 45.0, 87.4),
        SyntheticRow::minimal("NPole-Out-Opp", 225.0, 88.4),
        SyntheticRow::minimal("NPole-Side", 135.0, 88.5),
        SyntheticRow::minimal("NPole-Opposite", 225.0, 89.5),
        SyntheticRow::minimal("NPole-Exact", 0.0, 90.0),
        SyntheticRow::minimal("NPole-Close", 45.0, 89.8),
        // Südpol (Mitte 120.0, -89.5, r = 2.0°)
        SyntheticRow::minimal("SPole-Out", 300.0, -88.4),
        SyntheticRow::minimal("SPole-Opp", 300.0, -89.5),
        SyntheticRow::minimal("SPole-Close", 120.0, -89.8),
    ];

    let fits = build_fits(&rows);
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("cone.db");
    build_catalog_with_chunk_size(&db_path, &fits, 4096);
    let catalog = GalaxyCatalog::open(&db_path).expect("öffnen");

    let names = |list: Vec<Galaxy>| list.into_iter().map(|g| g.name).collect::<Vec<_>>();

    // Standard-Kegel um (10.68, 41.27), r = 2°
    assert_eq!(
        names(catalog.cone(10.68, 41.27, 2.0).expect("M31")),
        vec!["M31-Center", "M31-Near", "M31-Mid", "M31-Edge"]
    );

    // Über RA 0/360: Mitte 359.9° bzw. 0.1°
    assert_eq!(
        names(catalog.cone(359.9, 10.0, 0.30).expect("Wrap 359.9")),
        vec!["Wrap-B", "Wrap-A", "Wrap-C", "Wrap-D"]
    );
    assert_eq!(
        names(catalog.cone(0.1, 10.0, 0.30).expect("Wrap 0.1")),
        vec!["Wrap-D", "Wrap-C", "Wrap-B", "Wrap-E", "Wrap-A"]
    );

    // Nordpol und Südpol
    assert_eq!(
        names(catalog.cone(45.0, 89.5, 2.0).expect("Nordpol")),
        vec!["NPole-Close", "NPole-Exact", "NPole-Opposite", "NPole-Side"]
    );
    assert_eq!(names(catalog.cone(120.0, -89.5, 2.0).expect("Südpol")), vec!["SPole-Close", "SPole-Opp"]);

    // Grenze r = 20° ist erlaubt
    assert!(catalog.cone(10.68, 41.27, 20.0).is_ok());

    // Ungültige Eingaben -> Invalid
    for (ra, dec, r) in [
        (10.0, 41.0, 0.0),
        (10.0, 41.0, -0.1),
        (10.0, 41.0, 20.001),
        (10.0, 41.0, f64::NAN),
        (10.0, 41.0, f64::INFINITY),
        (f64::NAN, 41.0, 1.0),
        (f64::INFINITY, 41.0, 1.0),
        (10.0, f64::NAN, 1.0),
        (10.0, 90.1, 1.0),
        (10.0, -90.1, 1.0),
    ] {
        assert!(
            matches!(catalog.cone(ra, dec, r), Err(GalaxyError::Invalid(_))),
            "Ungültige Kegelsuche hätte scheitern müssen: ({ra}, {dec}, {r})"
        );
    }
}

/// Test 4: NaN-Werte werden `None`, `z_tech` bildet `SPEC`/`PHOT`/leer korrekt ab.
#[test]
fn nan_values_and_z_tech_mapping() {
    let rows = vec![
        SyntheticRow {
            name: "GAL SPEC".to_owned(),
            ra: 50.0,
            dec: 20.0,
            kind: "G".to_owned(),
            z: -0.001001,
            z_unc: 0.000012,
            z_tech: "SPEC".to_owned(),
            dist_mpc: 0.785,
            diam: 10800.0,
            diam_ba: 0.3215,
            diam_pa: 35.4,
            mag_ks: 0.985,
        },
        SyntheticRow {
            name: "GAL PHOT".to_owned(),
            ra: 50.1,
            dec: 20.0,
            kind: "QSO".to_owned(),
            z: 0.1425,
            z_unc: f32::NAN,
            z_tech: "PHOT".to_owned(),
            dist_mpc: f32::NAN,
            diam: f32::NAN,
            diam_ba: f32::NAN,
            diam_pa: f32::NAN,
            mag_ks: f32::NAN,
        },
        SyntheticRow {
            name: "GAL EMPTY".to_owned(),
            ra: 50.2,
            dec: 20.0,
            kind: "   ".to_owned(),
            z: f32::NAN,
            z_unc: f32::INFINITY,
            z_tech: "    ".to_owned(),
            dist_mpc: f32::NEG_INFINITY,
            diam: f32::NAN,
            diam_ba: f32::NAN,
            diam_pa: f32::NAN,
            mag_ks: f32::NAN,
        },
        SyntheticRow {
            name: "GAL UNKN".to_owned(),
            ra: 50.3,
            dec: 20.0,
            kind: "\0\0\0".to_owned(),
            z: 0.03,
            z_unc: f32::NAN,
            z_tech: "UNKN".to_owned(),
            dist_mpc: f32::NAN,
            diam: f32::NAN,
            diam_ba: f32::NAN,
            diam_pa: f32::NAN,
            mag_ks: f32::NAN,
        },
    ];

    let fits = build_fits(&rows);
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("values.db");
    build_catalog_with_chunk_size(&db_path, &fits, 512);

    let catalog = GalaxyCatalog::open(&db_path).expect("öffnen");
    let hits = catalog.cone(50.0, 20.0, 1.0).expect("cone");
    assert_eq!(hits.len(), 4);

    let spec = &hits[0];
    assert_eq!(spec.name, "GAL SPEC");
    assert_eq!(spec.kind, "G");
    assert_eq!(spec.z_spectroscopic, Some(true));
    assert!((spec.z.expect("z") - (-0.001001)).abs() < 1e-5);
    assert!((spec.z_unc.expect("z_unc") - 0.000012).abs() < 1e-5);
    assert!((spec.distance_mpc.expect("dist") - 0.785).abs() < 1e-2);
    assert!((spec.diameter_arcsec.expect("diam") - 10800.0).abs() < 0.05);
    assert!((spec.axis_ratio.expect("ba") - 0.3215).abs() < 1e-3);
    assert!((spec.position_angle.expect("pa") - 35.4).abs() < 0.05);
    assert!((spec.mag_ks.expect("mag") - 0.985).abs() < 1e-2);

    let phot = &hits[1];
    assert_eq!(phot.name, "GAL PHOT");
    assert_eq!(phot.kind, "QSO");
    assert_eq!(phot.z_spectroscopic, Some(false));
    assert!((phot.z.expect("z") - 0.1425).abs() < 1e-5);
    assert_eq!(phot.z_unc, None);
    assert_eq!(phot.distance_mpc, None);
    assert_eq!(phot.diameter_arcsec, None);
    assert_eq!(phot.axis_ratio, None);
    assert_eq!(phot.position_angle, None);
    assert_eq!(phot.mag_ks, None);

    let empty = &hits[2];
    assert_eq!(empty.name, "GAL EMPTY");
    assert_eq!(empty.kind, "");
    assert_eq!(empty.z, None);
    assert_eq!(empty.z_unc, None);
    assert_eq!(empty.z_spectroscopic, None);
    assert_eq!(empty.distance_mpc, None);

    let unkn = &hits[3];
    assert_eq!(unkn.name, "GAL UNKN");
    assert_eq!(unkn.kind, "");
    assert_eq!(unkn.z_spectroscopic, Some(false));
}

/// Test 5: Zeilen mit NaN-Position, ungültiger Deklination oder leerem Namen werden verworfen, aber gezählt.
#[test]
fn invalid_position_or_empty_name_rows_are_discarded_but_counted() {
    let rows = vec![
        SyntheticRow::minimal("VALID 1", 10.0, 20.0),
        SyntheticRow::minimal("NAN RA", f64::NAN, 20.0),
        SyntheticRow::minimal("NAN DEC", 10.0, f64::NAN),
        SyntheticRow::minimal("INF RA", f64::INFINITY, 20.0),
        SyntheticRow::minimal("DEC HIGH", 10.0, 90.5),
        SyntheticRow::minimal("DEC LOW", 10.0, -90.5),
        SyntheticRow::minimal("   ", 10.0, 20.0),
        SyntheticRow::minimal("\0\0\0\0", 10.0, 20.0),
        SyntheticRow::minimal("  \0  ", 10.0, 20.0),
        SyntheticRow::minimal("VALID WRAP", -0.5, -90.0),
        SyntheticRow::minimal("VALID 360", 360.0, 90.0),
    ];

    let fits = build_fits(&rows);
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("filtered.db");

    let mut builder = NedLvsBuilder::new(&db_path, "2026-04-24").expect("Builder");
    for chunk in fits.chunks(300) {
        builder.push(chunk).expect("push");
    }
    assert_eq!(builder.progress(), (11, Some(11)));
    let stats = builder.finish().expect("finish");
    assert_eq!(stats.rows_read, 11);
    assert_eq!(stats.rows_kept, 3);

    let catalog = GalaxyCatalog::open(&db_path).expect("öffnen");
    assert_eq!(catalog.len(), 3);
    let wrap_hits = catalog.cone(359.5, -90.0, 1.0).expect("Südpol");
    assert_eq!(wrap_hits.len(), 1);
    assert_eq!(wrap_hits[0].name, "VALID WRAP");
    assert_eq!(wrap_hits[0].ra, 359.5);
    assert_eq!(wrap_hits[0].dec, -90.0);

    let pole_hits = catalog.cone(0.0, 90.0, 1.0).expect("Nordpol");
    assert_eq!(pole_hits.len(), 1);
    assert_eq!(pole_hits[0].name, "VALID 360");
    assert_eq!(pole_hits[0].ra, 0.0);
    assert_eq!(pole_hits[0].dec, 90.0);
}

/// Test 6: Abgeschnittene Datei -> `Incomplete`, kein `target`, `.teil` weg; altes `target` bleibt erhalten.
#[test]
fn truncated_file_returns_incomplete_cleans_part_and_preserves_existing_target() {
    let rows: Vec<SyntheticRow> =
        (0..10).map(|i| SyntheticRow::minimal(&format!("GAL {i}"), f64::from(i) * 10.0, 15.0)).collect();
    let header_len = build_fits_headers(rows.len() as u64).len();
    let full = build_fits(&rows);
    // Genau 3 vollständige Zeilen plus eine halbe 4. Zeile
    let truncated = &full[..header_len + 3 * ROW_WIDTH + 50];

    let tmp = tempfile::tempdir().expect("tempdir");

    // Fall A: target existiert noch nicht
    let fresh_target = tmp.path().join("fresh.db");
    let mut builder = NedLvsBuilder::new(&fresh_target, "2026-04-24").expect("Builder");
    builder.push(truncated).expect("push");
    assert_eq!(builder.progress(), (3, Some(10)));
    let err = builder.finish().expect_err("unvollständig");
    assert!(matches!(err, GalaxyError::Incomplete { read: 3, expected: 10 }));
    assert!(!fresh_target.exists(), "target darf bei Fehler nicht entstehen");
    assert!(!part_path(&fresh_target).exists(), ".teil muss gelöscht sein");

    // Fall B: altes target existiert bereits und muss unversehrt bleiben
    let existing_target = tmp.path().join("existing.db");
    let original_bytes = b"alter katalog bleibt erhalten";
    std::fs::write(&existing_target, original_bytes).expect("altes target schreiben");

    let mut builder = NedLvsBuilder::new(&existing_target, "2026-05-01").expect("Builder");
    builder.push(truncated).expect("push");
    let err = builder.finish().expect_err("unvollständig");
    assert!(matches!(err, GalaxyError::Incomplete { read: 3, expected: 10 }));
    assert_eq!(std::fs::read(&existing_target).expect("lesen"), original_bytes);
    assert!(!part_path(&existing_target).exists(), ".teil muss gelöscht sein");

    // Fall C: abort() löscht .teil und lässt bestehendes target in Ruhe
    let mut builder = NedLvsBuilder::new(&existing_target, "2026-05-01").expect("Builder");
    builder.push(&full[..header_len + ROW_WIDTH]).expect("push");
    assert!(part_path(&existing_target).exists());
    builder.abort();
    assert!(!part_path(&existing_target).exists());
    assert_eq!(std::fs::read(&existing_target).expect("lesen"), original_bytes);

    // Fall D: vollständiger Bau ersetzt das alte target sauber
    let stats = build_catalog_with_chunk_size(&existing_target, &full, 1024);
    assert_eq!(stats.rows_kept, 10);
    assert!(!part_path(&existing_target).exists());
    let catalog = GalaxyCatalog::open(&existing_target).expect("ersetzte Datei öffnen");
    assert_eq!(catalog.len(), 10);
}

/// Test 7: `meta.format = 0` liefert `FormatMismatch`.
#[test]
fn format_mismatch_when_meta_format_is_zero() {
    let rows = vec![SyntheticRow::minimal("M 31", 10.6847, 41.2687)];
    let fits = build_fits(&rows);
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("version.db");
    build_catalog_with_chunk_size(&db_path, &fits, 4096);

    {
        let conn = Connection::open(&db_path).expect("SQLite öffnen");
        conn.execute("UPDATE meta SET format = 0", []).expect("format auf 0");
    }

    let err = match GalaxyCatalog::open(&db_path) {
        Ok(_) => panic!("FormatMismatch erwartet"),
        Err(err) => err,
    };
    assert!(matches!(
        err,
        GalaxyError::FormatMismatch { found: 0, expected } if expected == FORMAT_VERSION
    ));
}

/// Test 8: Großlauf mit 2,1 Mio. künstlichen Zeilen (Bauzeit, Dateigröße, Bytes/Zeile und Kegelsuche).
#[test]
#[ignore = "großer Laufzeittest mit 2,1 Mio. Zeilen"]
fn benchmark_two_point_one_million_rows() {
    const TOTAL_ROWS: usize = 2_103_732;
    const BATCH_ROWS: usize = 50_000;

    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("nedlvs_2m.db");

    let build_start = Instant::now();
    let mut builder = NedLvsBuilder::new(&db_path, "2026-04-24").expect("Builder");
    let headers = build_fits_headers(TOTAL_ROWS as u64);
    builder.push(&headers).expect("Kopf");

    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    let mut chunk = Vec::with_capacity(BATCH_ROWS * ROW_WIDTH);
    let mut written = 0usize;
    while written < TOTAL_ROWS {
        let batch = (TOTAL_ROWS - written).min(BATCH_ROWS);
        chunk.clear();
        for offset in 0..batch {
            let idx = written + offset;
            let ra = next_unit_f64(&mut rng) * 360.0;
            let sin_dec = next_unit_f64(&mut rng) * 2.0 - 1.0;
            let dec = sin_dec.asin().to_degrees();
            let z = (next_unit_f64(&mut rng) * 0.20) as f32;
            let has_diam = !idx.is_multiple_of(5);
            let row = SyntheticRow {
                name: realistic_name(idx),
                ra,
                dec,
                kind: "G".to_owned(),
                z,
                z_unc: if idx.is_multiple_of(3) { 0.00005 } else { 0.02 },
                z_tech: if idx.is_multiple_of(3) { "SPEC".to_owned() } else { "PHOT".to_owned() },
                dist_mpc: z * 4200.0,
                diam: if has_diam { 10.0 + (idx % 100) as f32 * 0.5 } else { f32::NAN },
                diam_ba: if has_diam { 0.3 + (idx % 70) as f32 * 0.01 } else { f32::NAN },
                diam_pa: if has_diam { (idx % 180) as f32 } else { f32::NAN },
                mag_ks: if !idx.is_multiple_of(4) { 11.0 + (idx % 50) as f32 * 0.1 } else { f32::NAN },
            };
            append_row(&mut chunk, &row);
        }
        builder.push(&chunk).expect("Batch");
        written += batch;
    }

    let rem = (TOTAL_ROWS * ROW_WIDTH) % BLOCK_SIZE;
    if rem != 0 {
        let pad = vec![0u8; BLOCK_SIZE - rem];
        builder.push(&pad).expect("Blockfüllung");
    }

    let stats = builder.finish().expect("finish");
    let build_elapsed = build_start.elapsed();
    let bytes_per_row = (stats.bytes as f64) / (stats.rows_kept as f64);
    let size_mib = (stats.bytes as f64) / (1024.0 * 1024.0);

    let catalog = GalaxyCatalog::open(&db_path).expect("öffnen");
    let cone_start = Instant::now();
    let hits = catalog.cone(10.68, 41.27, 3.0).expect("cone 3 deg");
    let cone_elapsed = cone_start.elapsed();
    let cone_warm_start = Instant::now();
    let hits_warm = catalog.cone(10.68, 41.27, 3.0).expect("cone 3 deg warm");
    let cone_warm_elapsed = cone_warm_start.elapsed();

    println!(
        "2,1 Mio. Zeilen: Bau {:.2} s, Größe {:.1} MiB ({bytes_per_row:.2} B/Zeile), \
         cone(r=3°) {} Treffer in {:.2} ms (warm {:.2} ms)",
        build_elapsed.as_secs_f64(),
        size_mib,
        hits.len(),
        cone_elapsed.as_secs_f64() * 1000.0,
        cone_warm_elapsed.as_secs_f64() * 1000.0,
    );

    assert_eq!(stats.rows_read, TOTAL_ROWS as u64);
    assert_eq!(stats.rows_kept, TOTAL_ROWS as u64);
    assert_eq!(hits.len(), hits_warm.len());
    assert!(bytes_per_row <= 130.0, "Datei zu groß: {bytes_per_row:.2} B/Zeile");
}
