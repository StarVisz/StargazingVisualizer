//! Erzeugt Prüfwerte für die TypeScript-Fassung von `wcs.rs` in `src/lib/sky/wcs-testwerte.json`.

use astro_sky::{Sip, Wcs};
use serde::Serialize;
use std::f64::consts::PI;

const DEG: f64 = PI / 180.0;

type SkyToPoint = (f64, f64, Option<[f64; 2]>);
type ContainsProbe = (f64, f64, bool);

#[derive(Serialize)]
struct Testwerte {
    faelle: Vec<Fall>,
}

#[derive(Serialize)]
struct Fall {
    name: String,
    wcs: Wcs,
    image_to_sky: Vec<[f64; 4]>,
    sky_to_image: Vec<SkyToPoint>,
    pixel_to_sky: Vec<[f64; 4]>,
    sky_to_pixel: Vec<SkyToPoint>,
    center: [f64; 2],
    scale_arcsec: f64,
    field_deg: [f64; 2],
    north_angle_deg: f64,
    mirrored: bool,
    footprint_3: Vec<[f64; 2]>,
    contains: Vec<ContainsProbe>,
}

/// Lösung aus den Tests in `wcs.rs` (Flammensternnebel, 2160x3840, SIP Ordnung 3).
fn with_sip() -> Wcs {
    Wcs {
        width: 2160,
        height: 3840,
        crval: [79.1318535649741, 34.3421623014597],
        crpix: [1080.5, 1920.5],
        cd: [
            [-0.0010218145158314312, -1.6831586996218317e-05],
            [-1.6872143977958598e-05, 0.0010219733485641118],
        ],
        sip: Some(Sip {
            a: vec![
                (0, 2, 2.23791634562263e-09),
                (0, 3, -8.84122346392651e-13),
                (1, 1, -1.77881210679155e-08),
                (1, 2, -2.1509889315009e-10),
                (2, 0, -3.05513794639359e-10),
                (2, 1, -5.2462698493962e-12),
                (3, 0, -2.6773712334297e-10),
            ],
            b: vec![
                (0, 2, 1.71840557575117e-08),
                (0, 3, -2.43768004645794e-10),
                (1, 1, 1.05144596934814e-08),
                (1, 2, 9.48760288909045e-12),
                (2, 0, 7.30547310654356e-09),
                (2, 1, -2.03986304676415e-10),
                (3, 0, -2.01222046036168e-11),
            ],
        }),
        top_down: false,
    }
}

fn build_case(name: &str, wcs: Wcs, extra_sky: &[(f64, f64)]) -> Fall {
    let w = f64::from(wcs.width);
    let h = f64::from(wcs.height);

    let mut image_to_sky = Vec::with_capacity(49);
    let mut sky_to_image = Vec::with_capacity(50 + extra_sky.len());
    for i in 0..7u32 {
        let frac_x = -0.1 + 1.2 * f64::from(i) / 6.0;
        let col = w * frac_x;
        for j in 0..7u32 {
            let frac_y = -0.1 + 1.2 * f64::from(j) / 6.0;
            let row = h * frac_y;
            let (ra, dec) = wcs.image_to_sky(col, row);
            image_to_sky.push([col, row, ra, dec]);
            sky_to_image.push((ra, dec, wcs.sky_to_image(ra, dec).map(|(x, y)| [x, y])));
        }
    }

    let corners = [(0.5, 0.5), (w + 0.5, 0.5), (w + 0.5, h + 0.5), (0.5, h + 0.5)];
    let mut pixel_to_sky = Vec::with_capacity(4);
    let mut sky_to_pixel = Vec::with_capacity(5 + extra_sky.len());
    for (x, y) in corners {
        let (ra, dec) = wcs.pixel_to_sky(x, y);
        pixel_to_sky.push([x, y, ra, dec]);
        sky_to_pixel.push((ra, dec, wcs.sky_to_pixel(ra, dec).map(|(px, py)| [px, py])));
    }

    for &(ra, dec) in extra_sky {
        sky_to_pixel.push((ra, dec, wcs.sky_to_pixel(ra, dec).map(|(px, py)| [px, py])));
        sky_to_image.push((ra, dec, wcs.sky_to_image(ra, dec).map(|(x, y)| [x, y])));
    }

    // Gegenpunkt zu crval liegt garantiert auf der abgewandten Himmelsseite (cos_c = -1).
    let back_ra = (wcs.crval[0] + 180.0).rem_euclid(360.0);
    let back_dec = -wcs.crval[1];
    let back_pixel = wcs.sky_to_pixel(back_ra, back_dec).map(|(x, y)| [x, y]);
    assert!(back_pixel.is_none(), "{name}: Gegenpunkt muss None liefern");
    sky_to_pixel.push((back_ra, back_dec, back_pixel));
    let back_image = wcs.sky_to_image(back_ra, back_dec).map(|(x, y)| [x, y]);
    assert!(back_image.is_none(), "{name}: Gegenpunkt im Bild muss None liefern");
    sky_to_image.push((back_ra, back_dec, back_image));

    let center_sky = wcs.center();
    let scale_arcsec = wcs.scale_arcsec();
    let field = wcs.field_deg();
    let north_angle_deg = wcs.north_angle_deg();
    let mirrored = wcs.mirrored();
    let footprint_3 = wcs.footprint(3).into_iter().map(|(ra, dec)| [ra, dec]).collect();

    // Randpunkt liegt 0,01 px innerhalb der Kante, damit Rundung im 1-ULP-Bereich nie über den Rand kippt.
    let contains_points = [
        wcs.image_to_sky(w * 0.5, h * 0.5),
        wcs.image_to_sky(w - 0.01, h * 0.5),
        wcs.image_to_sky(w * 1.2, h * 0.5),
    ];
    let contains = contains_points
        .into_iter()
        .map(|(ra, dec)| (ra, dec, wcs.contains(ra, dec)))
        .collect();

    Fall {
        name: name.to_string(),
        wcs,
        image_to_sky,
        sky_to_image,
        pixel_to_sky,
        sky_to_pixel,
        center: [center_sky.0, center_sky.1],
        scale_arcsec,
        field_deg: [field.0, field.1],
        north_angle_deg,
        mirrored,
        footprint_3,
        contains,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sip = with_sip();
    let (sin30, cos30) = (30.0 * DEG).sin_cos();
    let scale = 0.001;

    let distortion_base = Wcs { width: 2000, height: 2000, crval: [10.0, 0.0], ..sip.clone() };
    let distortion_cd = [[-0.001, 0.0], [0.0, 0.001]];
    let barrel = Wcs {
        crpix: [1000.5, 1000.5],
        cd: distortion_cd,
        sip: Some(Sip { a: vec![(3, 0, -2e-8)], b: vec![] }),
        ..distortion_base.clone()
    };
    let barrel_linear = Wcs { sip: None, ..barrel.clone() };
    // Ein Punkt jenseits des Umkehrpunkts (Newton-Abbruch) und einer jenseits der Abstandsgrenze.
    let barrel_extra = [
        barrel_linear.pixel_to_sky(3750.5, 1000.5),
        barrel_linear.pixel_to_sky(4500.5, 1000.5),
    ];

    let pincushion = Wcs {
        crpix: [0.5, 1000.5],
        cd: distortion_cd,
        sip: Some(Sip { a: vec![(3, 0, 1e-7)], b: vec![] }),
        ..distortion_base
    };
    let pincushion_extra = [pincushion.pixel_to_sky(2000.5, 1000.5)];

    let resized_half = sip.resized(1080, 1920);

    let daten = Testwerte {
        faelle: vec![
            build_case("sip", sip.clone(), &[]),
            build_case("ohne_sip", Wcs { sip: None, ..sip.clone() }, &[]),
            build_case("top_down", Wcs { top_down: true, ..sip.clone() }, &[]),
            build_case(
                "beschnitten",
                Wcs { width: 600, height: 600, crpix: [-479.5, -1319.5], ..sip.clone() },
                &[],
            ),
            build_case("ueber_null_stunden", Wcs { crval: [359.95, 10.0], sip: None, ..sip.clone() }, &[]),
            build_case("polnahe", Wcs { crval: [120.0, 89.2], sip: None, ..sip.clone() }, &[]),
            build_case(
                "gedreht_30",
                Wcs {
                    cd: [[-scale * cos30, -scale * sin30], [-scale * sin30, scale * cos30]],
                    sip: None,
                    ..sip.clone()
                },
                &[],
            ),
            build_case(
                "gespiegelt_30",
                Wcs {
                    cd: [[scale * cos30, scale * sin30], [-scale * sin30, scale * cos30]],
                    sip: None,
                    ..sip
                },
                &[],
            ),
            build_case("tonne_rueckfall", barrel, &barrel_extra),
            build_case("kissen_konvergiert", pincushion, &pincushion_extra),
            build_case("skaliert_halb", resized_half, &[]),
        ],
    };

    let json = serde_json::to_string_pretty(&daten)?;
    std::fs::write("src/lib/sky/wcs-testwerte.json", format!("{json}\n"))?;
    Ok(())
}
