use astro_night::{
    Darkness, Equatorial, Site, Twilight, airmass, angular_separation, curve, darkness, horizontal,
    julian_day, moon_illumination, moon_position, moon_topocentric, parse_utc, precess_from_j2000,
    sidereal_time, sky_at, sun_position, twilight,
};
use std::hint::black_box;
use std::time::Instant;

const DELTA_T_DAYS: f64 = 69.2 / 86_400.0;

fn site_50_10() -> Site {
    Site::new(50.0, 10.0).unwrap()
}

fn utc_ms(text: &str) -> i64 {
    parse_utc(text).unwrap_or_else(|| panic!("ungueltiges Testdatum {text}"))
}

fn jd_from_utc(text: &str) -> f64 {
    julian_day(utc_ms(text))
}

fn jd_ut_from_td(text: &str) -> f64 {
    jd_from_utc(text) - DELTA_T_DAYS
}

fn angle_diff_deg(a: f64, b: f64) -> f64 {
    let mut d = (a - b).rem_euclid(360.0);
    if d > 180.0 {
        d = 360.0 - d;
    }
    d
}

fn assert_close(actual: f64, expected: f64, tol: f64, label: &str) {
    let diff = (actual - expected).abs();
    assert!(diff <= tol, "{label}: erwartet {expected}, erhalten {actual} (Abweichung {diff} > {tol})");
}

fn assert_angle_close(actual: f64, expected: f64, tol: f64, label: &str) {
    let diff = angle_diff_deg(actual, expected);
    assert!(diff <= tol, "{label}: erwartet {expected}°, erhalten {actual}° (Abweichung {diff}° > {tol}°)");
}

fn assert_time_opt_close(actual: Option<i64>, expected: Option<&str>, label: &str) {
    match (actual, expected) {
        (None, None) => {}
        (Some(got), Some(exp_str)) => {
            let exp = utc_ms(exp_str);
            let diff_ms = (got - exp).abs();
            assert!(
                diff_ms <= 60_000,
                "{label}: erwartet {exp_str} ({exp} ms), erhalten {got} ms (Abweichung {:.1} s > 60 s)",
                diff_ms as f64 / 1_000.0
            );
        }
        (got, exp) => panic!("{label}: erwartet {exp:?}, erhalten {got:?}"),
    }
}

#[test]
fn referenz_himmel_tabelle() {
    struct Row {
        name: &'static str,
        utc: &'static str,
        ra: f64,
        dec: f64,
        sun_h: f64,
        moon_h: f64,
        moon_illum: f64,
        moon_waxing: bool,
        target_h: f64,
        target_az: f64,
        moon_sep: f64,
    }

    let rows = [
        Row {
            name: "C 9 / 2026-12-06",
            utc: "2026-12-06T21:00:00Z",
            ra: 344.500_005,
            dec: 62.787_778,
            sun_h: -52.464,
            moon_h: -62.766,
            moon_illum: 0.0450,
            moon_waxing: false,
            target_h: 57.795,
            target_az: 315.022,
            moon_sep: 123.127,
        },
        Row {
            name: "M 31 / 2026-03-14",
            utc: "2026-03-14T02:30:00Z",
            ra: 10.684_7,
            dec: 41.269_0,
            sun_h: -29.146,
            moon_h: -11.955,
            moon_illum: 0.2523,
            moon_waxing: false,
            target_h: 4.695,
            target_az: 20.825,
            moon_sep: 96.114,
        },
        Row {
            name: "M 27 / 2025-08-20",
            utc: "2025-08-20T22:00:00Z",
            ra: 299.901_7,
            dec: 22.721_1,
            sun_h: -25.252,
            moon_h: -16.470,
            moon_illum: 0.0634,
            moon_waxing: false,
            target_h: 61.832,
            target_az: 198.407,
            moon_sep: 133.895,
        },
        Row {
            name: "M 13 / 2026-06-21",
            utc: "2026-06-21T23:30:00Z",
            ra: 250.423_5,
            dec: 36.461_3,
            sun_h: -16.544,
            moon_h: -4.664,
            moon_illum: 0.5080,
            moon_waxing: true,
            target_h: 69.119,
            target_az: 237.779,
            moon_sep: 77.025,
        },
        Row {
            name: "M 42 / 2026-01-03",
            utc: "2026-01-03T20:00:00Z",
            ra: 83.822_1,
            dec: -5.391_1,
            sun_h: -41.920,
            moon_h: 39.199,
            moon_illum: 0.9963,
            moon_waxing: false,
            target_h: 28.591,
            target_az: 144.635,
            moon_sep: 41.008,
        },
    ];

    let site = site_50_10();
    for row in rows {
        let target = Equatorial { ra: row.ra, dec: row.dec };
        let ms = utc_ms(row.utc);
        let jd = julian_day(ms);

        let sky = sky_at(target, ms, Some(site));
        assert_close(sky.sun_altitude.unwrap(), row.sun_h, 0.05, &format!("{} Sonne h", row.name));
        assert_close(sky.moon_altitude.unwrap(), row.moon_h, 0.1, &format!("{} Mond h", row.name));
        assert_close(sky.moon_illumination, row.moon_illum, 0.005, &format!("{} Mond beleuchtet", row.name));
        assert_eq!(sky.moon_waxing, row.moon_waxing, "{} Mond zunehmend", row.name);
        assert_close(sky.target_altitude.unwrap(), row.target_h, 0.05, &format!("{} Ziel h", row.name));
        assert_close(sky.moon_separation, row.moon_sep, 0.1, &format!("{} Mondabstand", row.name));

        // Einzel-Funktionen (inkl. Azimut) gegen dieselbe Zeile prüfen.
        let target_date = precess_from_j2000(target, jd);
        let target_hor = horizontal(target_date, jd, site);
        assert_close(target_hor.altitude, row.target_h, 0.05, &format!("{} horizontal Ziel h", row.name));
        assert_angle_close(
            target_hor.azimuth,
            row.target_az,
            0.05,
            &format!("{} horizontal Ziel Az", row.name),
        );

        let moon_topo = moon_topocentric(&moon_position(jd), jd, site);
        let moon_hor = horizontal(moon_topo, jd, site);
        assert_close(moon_hor.altitude, row.moon_h, 0.1, &format!("{} horizontal Mond h", row.name));

        let sun_hor = horizontal(sun_position(jd), jd, site);
        assert_close(sun_hor.altitude, row.sun_h, 0.05, &format!("{} horizontal Sonne h", row.name));
    }
}

#[test]
fn referenz_daemmerung_tabelle() {
    let site = site_50_10();

    let dec6 = twilight("2026-12-06", site).unwrap();
    assert_time_opt_close(dec6.sunset, Some("2026-12-06T15:18:53Z"), "2026-12-06 sunset");
    assert_time_opt_close(dec6.civil_dusk, Some("2026-12-06T15:56:45Z"), "2026-12-06 civil_dusk");
    assert_time_opt_close(dec6.nautical_dusk, Some("2026-12-06T16:37:50Z"), "2026-12-06 nautical_dusk");
    assert_time_opt_close(dec6.astronomical_dusk, Some("2026-12-06T17:16:59Z"), "2026-12-06 astro_dusk");
    assert_time_opt_close(dec6.astronomical_dawn, Some("2026-12-07T05:05:41Z"), "2026-12-06 astro_dawn");
    assert_time_opt_close(dec6.nautical_dawn, Some("2026-12-07T05:44:53Z"), "2026-12-06 nautical_dawn");
    assert_time_opt_close(dec6.civil_dawn, Some("2026-12-07T06:26:03Z"), "2026-12-06 civil_dawn");
    assert_time_opt_close(dec6.sunrise, Some("2026-12-07T07:04:00Z"), "2026-12-06 sunrise");

    let mar13 = twilight("2026-03-13", site).unwrap();
    assert_time_opt_close(mar13.sunset, Some("2026-03-13T17:21:32Z"), "2026-03-13 sunset");
    assert_time_opt_close(mar13.civil_dusk, Some("2026-03-13T17:53:44Z"), "2026-03-13 civil_dusk");
    assert_time_opt_close(mar13.nautical_dusk, Some("2026-03-13T18:31:24Z"), "2026-03-13 nautical_dusk");
    assert_time_opt_close(mar13.astronomical_dusk, Some("2026-03-13T19:09:58Z"), "2026-03-13 astro_dusk");
    assert_time_opt_close(mar13.astronomical_dawn, Some("2026-03-14T03:47:52Z"), "2026-03-13 astro_dawn");
    assert_time_opt_close(mar13.nautical_dawn, Some("2026-03-14T04:26:23Z"), "2026-03-13 nautical_dawn");
    assert_time_opt_close(mar13.civil_dawn, Some("2026-03-14T05:03:58Z"), "2026-03-13 civil_dawn");
    assert_time_opt_close(mar13.sunrise, Some("2026-03-14T05:36:05Z"), "2026-03-13 sunrise");

    let jun21 = twilight("2026-06-21", site).unwrap();
    assert_time_opt_close(jun21.sunset, Some("2026-06-21T19:32:57Z"), "2026-06-21 sunset");
    assert_time_opt_close(jun21.civil_dusk, Some("2026-06-21T20:17:37Z"), "2026-06-21 civil_dusk");
    assert_time_opt_close(jun21.nautical_dusk, Some("2026-06-21T21:23:19Z"), "2026-06-21 nautical_dusk");
    assert_time_opt_close(jun21.astronomical_dusk, None, "2026-06-21 astro_dusk");
    assert_time_opt_close(jun21.astronomical_dawn, None, "2026-06-21 astro_dawn");
    assert_time_opt_close(jun21.nautical_dawn, Some("2026-06-22T01:20:31Z"), "2026-06-21 nautical_dawn");
    assert_time_opt_close(jun21.civil_dawn, Some("2026-06-22T02:26:13Z"), "2026-06-21 civil_dawn");
    assert_time_opt_close(jun21.sunrise, Some("2026-06-22T03:10:53Z"), "2026-06-21 sunrise");
}

#[test]
fn referenz_sternzeit() {
    assert_angle_close(
        sidereal_time(jd_from_utc("1987-04-10T00:00:00Z")),
        197.692_26,
        0.001,
        "GST 1987-04-10T00:00Z",
    );
    assert_angle_close(
        sidereal_time(jd_from_utc("1987-04-10T19:21:00Z")),
        128.736_92,
        0.001,
        "GST 1987-04-10T19:21Z",
    );
    assert_angle_close(
        sidereal_time(jd_from_utc("2026-12-06T21:00:00Z")),
        30.660_02,
        0.001,
        "GST 2026-12-06T21:00Z",
    );
}

#[test]
fn referenz_praezession_mit_nutation() {
    let p1 = precess_from_j2000(
        Equatorial { ra: 344.500_005, dec: 62.787_778 },
        jd_from_utc("2026-12-06T21:00:00Z"),
    );
    assert_angle_close(p1.ra, 344.765_7, 0.003, "C 9 RA");
    assert_close(p1.dec, 62.932_8, 0.003, "C 9 Dec");

    let p2 =
        precess_from_j2000(Equatorial { ra: 10.684_7, dec: 41.269_0 }, jd_from_utc("2026-03-14T02:30:00Z"));
    assert_angle_close(p2.ra, 11.044_3, 0.003, "M 31 RA");
    assert_close(p2.dec, 41.413_5, 0.003, "M 31 Dec");
}

#[test]
fn referenz_mondphasen() {
    let (k_new, _) = moon_illumination(jd_from_utc("2026-12-09T00:52:31Z"));
    assert_close(k_new, 0.001_6, 0.005, "Neumond 2026-12-09");

    let (k_first, wax_first) = moon_illumination(jd_from_utc("2026-12-17T05:43:14Z"));
    assert_close(k_first, 0.501_3, 0.005, "Erstes Viertel 2026-12-17");
    assert!(wax_first);

    let (k_full, _) = moon_illumination(jd_from_utc("2026-12-24T01:28:45Z"));
    assert_close(k_full, 0.998_9, 0.005, "Vollmond 2026-12-24");

    let (k_last, wax_last) = moon_illumination(jd_from_utc("2026-12-30T19:00:07Z"));
    assert_close(k_last, 0.501_3, 0.005, "Letztes Viertel 2026-12-30");
    assert!(!wax_last);
}

#[test]
fn referenz_meeus_beispiele() {
    // Beispiel 25.a: 1992-10-13 0h TD.
    let sun = sun_position(jd_ut_from_td("1992-10-13T00:00:00Z"));
    assert_angle_close(sun.ra, 198.380_83, 0.005, "Beispiel 25.a RA");
    assert_close(sun.dec, -7.785_07, 0.005, "Beispiel 25.a Dec");

    // Beispiel 47.a: 1992-04-12 0h TD.
    let jd_47a = jd_ut_from_td("1992-04-12T00:00:00Z");
    let moon = moon_position(jd_47a);
    assert_angle_close(moon.equatorial.ra, 134.688_470, 0.005, "Beispiel 47.a RA");
    assert_close(moon.equatorial.dec, 13.768_368, 0.005, "Beispiel 47.a Dec");
    assert_close(moon.distance_km, 368_409.7, 20.0, "Beispiel 47.a Abstand");

    // Beispiel 48.a: 1992-04-12 0h TD.
    let (k, waxing) = moon_illumination(jd_47a);
    assert_close(k, 0.678_6, 0.005, "Beispiel 48.a Beleuchtung");
    assert!(waxing);
}

#[test]
fn parse_utc_alle_formen_und_fehler() {
    assert_eq!(parse_utc("2026-12-06T19:59:39.372914"), Some(1_796_587_179_372));
    assert_eq!(parse_utc("2026-12-06T19:59:39.372914Z"), Some(1_796_587_179_372));
    assert_eq!(parse_utc("2026-12-06T19:59:39"), Some(1_796_587_179_000));
    assert_eq!(parse_utc("2026-12-06T19:59:39Z"), Some(1_796_587_179_000));
    assert_eq!(parse_utc("2026-12-06T19:59"), Some(1_796_587_140_000));
    assert_eq!(parse_utc("2026-12-06 19:59:39"), Some(1_796_587_179_000));
    assert_eq!(parse_utc("  2026-12-06  "), Some(1_796_515_200_000));

    assert!(parse_utc("2024-02-29").is_some());
    assert!(parse_utc("2026-02-29").is_none());

    for invalid in [
        "",
        "2026-13-01",
        "2026-02-30",
        "2026-12-06T24:00:00",
        "2026-12-06T19:59:39+01:00",
        "gestern",
        "0999-12-31",
        "3001-01-01",
    ] {
        assert_eq!(parse_utc(invalid), None, "erwartete None fuer {invalid:?}");
    }
}

#[test]
fn darkness_alle_grenzen() {
    assert_eq!(darkness(-0.832), Darkness::Day);
    assert_eq!(darkness(-0.833), Darkness::Day);
    assert_eq!(darkness(-0.834), Darkness::Civil);

    assert_eq!(darkness(-5.999), Darkness::Civil);
    assert_eq!(darkness(-6.0), Darkness::Civil);
    assert_eq!(darkness(-6.001), Darkness::Nautical);

    assert_eq!(darkness(-11.999), Darkness::Nautical);
    assert_eq!(darkness(-12.0), Darkness::Nautical);
    assert_eq!(darkness(-12.001), Darkness::Astronomical);

    assert_eq!(darkness(-17.999), Darkness::Astronomical);
    assert_eq!(darkness(-18.0), Darkness::Astronomical);
    assert_eq!(darkness(-18.001), Darkness::Dark);

    assert_eq!(darkness(f64::NAN), Darkness::Day);
}

#[test]
fn airmass_referenzwerte() {
    assert_close(airmass(90.0).unwrap(), 1.0, 0.001, "airmass 90°");
    let am30 = airmass(30.0).unwrap();
    assert!(am30 > 1.98 && am30 < 2.0, "airmass 30° war {am30}");
    let am0 = airmass(0.0).unwrap();
    assert!(am0.is_finite() && am0 > 30.0, "airmass 0° war {am0}");
    assert!(airmass(-1.0).is_none());
    assert!(airmass(f64::NAN).is_none());
}

#[test]
fn angular_separation_genauigkeit_und_pole() {
    let p1 = Equatorial { ra: 42.0, dec: 30.0 };
    let p2 = Equatorial { ra: 42.0, dec: 30.0 + 1.0 / 3_600.0 };
    assert_close(angular_separation(p1, p2), 1.0 / 3_600.0, 1e-9, "1 Bogensekunde Abstand");

    let opp = angular_separation(Equatorial { ra: 15.0, dec: 20.0 }, Equatorial { ra: 195.0, dec: -20.0 });
    assert_close(opp, 180.0, 1e-12, "Gegenueberliegende Punkte");

    let poles = angular_separation(Equatorial { ra: 0.0, dec: 90.0 }, Equatorial { ra: 270.0, dec: -90.0 });
    assert_close(poles, 180.0, 1e-12, "Nordpol zu Suedpol");

    let same_pole =
        angular_separation(Equatorial { ra: 10.0, dec: 90.0 }, Equatorial { ra: 250.0, dec: 90.0 });
    assert_close(same_pole, 0.0, 1e-12, "Nordpol zu Nordpol");
}

#[test]
fn curve_punkte_begrenzung_und_fehler() {
    let target = Equatorial { ra: 344.500_005, dec: 62.787_778 };
    let site = site_50_10();
    let from = utc_ms("2026-12-06T18:00:00Z");
    let to = utc_ms("2026-12-06T22:00:00Z");

    let pts = curve(target, site, from, to, 30 * 60 * 1_000);
    assert_eq!(pts.len(), 9);
    assert_eq!(pts.first().unwrap().unix_ms, from);
    assert_eq!(pts.last().unwrap().unix_ms, to);

    let capped = curve(target, site, from, to, 1_000);
    assert_eq!(capped.len(), 2_000);
    assert_eq!(capped.first().unwrap().unix_ms, from);
    assert_eq!(capped.last().unwrap().unix_ms, to);

    assert!(curve(target, site, to, from, 60_000).is_empty());
    assert!(curve(target, site, from, to, 0).is_empty());
    assert!(curve(target, site, from, to, -10).is_empty());
}

#[test]
fn twilight_polartag_und_ungueltiges_datum() {
    let polar = Site::new(71.0, 10.0).unwrap();
    let tw = twilight("2026-06-21", polar).unwrap();
    assert_eq!(tw, Twilight::default());

    assert!(twilight("2026-02-30", site_50_10()).is_none());
    assert!(twilight("ungueltig", site_50_10()).is_none());
}

#[test]
fn unsinnige_eingaben_ohne_panik() {
    let site = site_50_10();
    let nan_target = Equatorial { ra: f64::NAN, dec: f64::NAN };
    let over_dec = Equatorial { ra: 400.0, dec: 120.0 };

    let _ = sky_at(nan_target, utc_ms("2026-12-06T21:00:00Z"), Some(site));
    let _ = sky_at(over_dec, i64::MAX, Some(site));
    let _ = sky_at(over_dec, i64::MIN, None);
    assert!(curve(over_dec, site, -2_000_000_000_000_000, 0, 1_000).is_empty());
    assert!(twilight("9999-01-01", site).is_none());
}

#[test]
#[ignore]
fn geschwindigkeit_20000_aufrufe() {
    let target = Equatorial { ra: 344.500_005, dec: 62.787_778 };
    let site = Some(site_50_10());
    let start_ms = utc_ms("2026-12-06T18:00:00Z");

    let t0 = Instant::now();
    let mut acc = 0.0_f64;
    for i in 0..20_000_i64 {
        let sky = sky_at(black_box(target), black_box(start_ms + i * 1_000), site);
        acc += sky.moon_separation;
    }
    let elapsed = t0.elapsed();
    let us_per_call = elapsed.as_secs_f64() * 1_000_000.0 / 20_000.0;
    println!(
        "20.000 x sky_at: {:.2} ms ({:.2} us/Aufruf, Summe {:.1})",
        elapsed.as_secs_f64() * 1_000.0,
        us_per_call,
        black_box(acc)
    );
}
