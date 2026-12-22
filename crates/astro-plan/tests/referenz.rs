use astro_night::{Equatorial, Site, julian_day, parse_utc, sidereal_time, sky_at};
use astro_plan::{
    DIRECTIONS, DirectionChoice, NightKind, NightSky, SECTOR_DEG, Sight, SkyWindow, YearSky, Zone, horizon_frame,
};
use std::hint::black_box;
use std::time::Instant;

const M42: Equatorial = Equatorial { ra: 83.822_1, dec: -5.391_1 };
const M31: Equatorial = Equatorial { ra: 10.684_7, dec: 41.269_0 };
const NGC7000: Equatorial = Equatorial { ra: 314.695_8, dec: 44.330_0 };
const M81: Equatorial = Equatorial { ra: 148.888_2, dec: 69.065_3 };
const M8: Equatorial = Equatorial { ra: 270.904_2, dec: -24.386_7 };

fn site_50_10() -> Site {
    Site::new(50.0, 10.0).unwrap()
}

fn obstacles_altitude(azimuth: f64) -> f64 {
    let mut h = [0.0; 36];
    for slot in &mut h[6..=11] {
        *slot = 45.0;
    }
    for slot in &mut h[17..=19] {
        *slot = 30.0;
    }
    if !azimuth.is_finite() {
        return 90.0;
    }
    let mut az = azimuth.rem_euclid(360.0);
    if az >= 360.0 {
        az = 0.0;
    }
    let pos = az / 10.0;
    let floor = pos.floor();
    let idx0 = (floor as usize) % 36;
    let idx1 = (idx0 + 1) % 36;
    let frac = (pos - floor).clamp(0.0, 1.0);
    h[idx0] + (h[idx1] - h[idx0]) * frac
}

fn usable_free(_azimuth: f64, altitude: f64) -> bool {
    altitude >= 20.0
}

fn usable_obstacles(azimuth: f64, altitude: f64) -> bool {
    altitude >= 20.0_f64.max(obstacles_altitude(azimuth))
}

fn utc_ms(text: &str) -> i64 {
    parse_utc(text).unwrap_or_else(|| panic!("ungueltiges Testdatum {text}"))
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

fn assert_time_close(actual_ms: i64, expected_utc: &str, tol_s: i64, label: &str) {
    let exp = utc_ms(expected_utc);
    let diff_ms = (actual_ms - exp).abs();
    assert!(
        diff_ms <= tol_s * 1_000,
        "{label}: erwartet {expected_utc} ({exp} ms), erhalten {actual_ms} ms (Abweichung {:.1} s > {tol_s} s)",
        diff_ms as f64 / 1_000.0
    );
}

fn assert_usable_min(actual_ms: i64, expected_min: f64, label: &str) {
    let actual_min = actual_ms as f64 / 60_000.0;
    assert_close(actual_min, expected_min, 1.5, label);
}

#[test]
fn referenz_nacht_2026_12_19() {
    let site = site_50_10();

    let sky = NightSky::new("2026-12-19", site).unwrap();
    let night = sky.night();
    assert_eq!(night.kind, NightKind::Dark);
    assert_time_close(night.from_ms, "2026-12-19T17:18:56Z", 60, "2026-12-19 from_ms");
    assert_time_close(night.to_ms, "2026-12-20T05:15:42Z", 60, "2026-12-19 to_ms");
    assert_close(night.moon_illumination, 0.776_2, 0.005, "2026-12-19 Mondbeleuchtung");
    assert!(night.moon_waxing, "2026-12-19 Mond zunehmend");

    struct Row {
        name: &'static str,
        target: Equatorial,
        usable_min: f64,
        from: &'static str,
        to: &'static str,
        best_alt: f64,
        best_az: Option<f64>,
        best_time: &'static str,
        moon_alt_at_best: f64,
        moon_sep_at_best: f64,
    }

    let rows = [
        Row {
            name: "M 42",
            target: M42,
            usable_min: 396.7,
            from: "2026-12-19T19:44:03Z",
            to: "2026-12-20T02:20:43Z",
            best_alt: 34.63,
            best_az: Some(179.9),
            best_time: "2026-12-19T23:02:00Z",
            moon_alt_at_best: 33.1,
            moon_sep_at_best: 60.4,
        },
        Row {
            name: "M 31",
            target: M31,
            usable_min: 490.6,
            from: "2026-12-19T17:18:56Z",
            to: "2026-12-20T01:29:32Z",
            best_alt: 81.42,
            best_az: None,
            best_time: "2026-12-19T18:10:00Z",
            moon_alt_at_best: 53.0,
            moon_sep_at_best: 29.2,
        },
        Row {
            name: "NGC 7000",
            target: NGC7000,
            usable_min: 286.9,
            from: "2026-12-19T17:18:56Z",
            to: "2026-12-19T22:05:51Z",
            best_alt: 60.61,
            best_az: Some(275.9),
            best_time: "2026-12-19T17:18:56Z",
            moon_alt_at_best: 48.5,
            moon_sep_at_best: 65.5,
        },
        Row {
            name: "M 81",
            target: M81,
            usable_min: 716.8,
            from: "2026-12-19T17:18:56Z",
            to: "2026-12-20T05:15:42Z",
            best_alt: 71.06,
            best_az: Some(0.0),
            best_time: "2026-12-20T03:22:00Z",
            moon_alt_at_best: -5.1,
            moon_sep_at_best: 84.6,
        },
    ];

    for row in rows {
        let res = sky.evaluate(row.target, usable_free);
        assert_eq!(res.spans.len(), 1, "{} spans", row.name);
        assert_usable_min(res.usable_ms, row.usable_min, &format!("{} nutzbar", row.name));
        assert_time_close(res.spans[0].from_ms, row.from, 60, &format!("{} Beginn", row.name));
        assert_time_close(res.spans[0].to_ms, row.to, 60, &format!("{} Ende", row.name));

        let best = res.best.unwrap();
        assert_close(best.altitude, row.best_alt, 0.1, &format!("{} hoechster Stand", row.name));
        if let Some(az) = row.best_az {
            assert_angle_close(best.azimuth, az, 0.3, &format!("{} Azimut", row.name));
        }
        assert_time_close(best.unix_ms, row.best_time, 180, &format!("{} bester Zeitpunkt", row.name));

        let sky_best = sky_at(row.target, best.unix_ms, Some(site));
        assert_close(
            sky_best.moon_altitude.unwrap(),
            row.moon_alt_at_best,
            0.2,
            &format!("{} Mondhoehe am besten Zeitpunkt", row.name),
        );
        assert_close(
            sky_best.moon_separation,
            row.moon_sep_at_best,
            0.3,
            &format!("{} Mondabstand am besten Zeitpunkt", row.name),
        );

        let min_sep = res.moon_separation.unwrap();
        assert!(
            min_sep <= row.moon_sep_at_best + 0.3 && min_sep >= row.moon_sep_at_best - 8.0,
            "{} min Mondabstand {min_sep}° ausserhalb [{}, {}]",
            row.name,
            row.moon_sep_at_best - 8.0,
            row.moon_sep_at_best + 0.3
        );

        // Mit Hindernissen ergeben sich in dieser Nacht dieselben Werte.
        let with_obs = sky.evaluate(row.target, usable_obstacles);
        assert_eq!(with_obs, res, "{} mit Hindernissen", row.name);
    }

    let m8_free = sky.evaluate(M8, usable_free);
    assert_eq!(m8_free.usable_ms, 0);
    assert!(m8_free.spans.is_empty());
    assert!(m8_free.best.is_none());
    assert_eq!(sky.evaluate(M8, usable_obstacles), m8_free);
}

#[test]
fn referenz_nacht_2026_06_21() {
    let site = site_50_10();

    let sky = NightSky::new("2026-06-21", site).unwrap();
    let night = sky.night();
    assert_eq!(night.kind, NightKind::Twilight);
    assert_time_close(night.from_ms, "2026-06-21T21:23:18Z", 60, "2026-06-21 from_ms");
    assert_time_close(night.to_ms, "2026-06-22T01:20:31Z", 60, "2026-06-21 to_ms");
    assert_close(night.moon_illumination, 0.507_4, 0.005, "2026-06-21 Mondbeleuchtung");

    // M 31 frei und mit Hindernissen.
    let m31_free = sky.evaluate(M31, usable_free);
    assert_eq!(m31_free.spans.len(), 1);
    assert_usable_min(m31_free.usable_ms, 156.8, "2026-06-21 M 31 frei");
    assert_time_close(m31_free.spans[0].from_ms, "2026-06-21T22:43:42Z", 60, "M 31 frei Beginn");
    assert_time_close(m31_free.spans[0].to_ms, "2026-06-22T01:20:31Z", 60, "M 31 frei Ende");
    let b = m31_free.best.unwrap();
    assert_close(b.altitude, 41.78, 0.1, "M 31 frei hoechster Stand");
    assert_time_close(b.unix_ms, "2026-06-22T01:20:31Z", 180, "M 31 frei bester Zeitpunkt");

    let m31_obs = sky.evaluate(M31, usable_obstacles);
    assert_eq!(m31_obs.spans.len(), 1);
    assert_usable_min(m31_obs.usable_ms, 48.0, "2026-06-21 M 31 Hindernisse");
    assert_time_close(m31_obs.spans[0].from_ms, "2026-06-21T22:43:42Z", 60, "M 31 Hindernisse Beginn");
    assert_time_close(m31_obs.spans[0].to_ms, "2026-06-21T23:31:40Z", 60, "M 31 Hindernisse Ende");
    let b = m31_obs.best.unwrap();
    assert_close(b.altitude, 26.11, 0.1, "M 31 Hindernisse hoechster Stand");
    assert_angle_close(b.azimuth, 55.8, 0.3, "M 31 Hindernisse Azimut");

    // NGC 7000 frei und mit Hindernissen.
    let ngc_free = sky.evaluate(NGC7000, usable_free);
    assert_eq!(ngc_free.spans.len(), 1);
    assert_usable_min(ngc_free.usable_ms, 237.2, "2026-06-21 NGC 7000 frei");
    assert_time_close(ngc_free.spans[0].from_ms, "2026-06-21T21:23:18Z", 60, "NGC 7000 frei Beginn");
    assert_time_close(ngc_free.spans[0].to_ms, "2026-06-22T01:20:31Z", 60, "NGC 7000 frei Ende");
    let b = ngc_free.best.unwrap();
    assert_close(b.altitude, 78.68, 0.1, "NGC 7000 frei hoechster Stand");
    assert_time_close(b.unix_ms, "2026-06-22T01:20:31Z", 180, "NGC 7000 frei bester Zeitpunkt");

    let ngc_obs = sky.evaluate(NGC7000, usable_obstacles);
    assert_eq!(ngc_obs.spans.len(), 1);
    assert_usable_min(ngc_obs.usable_ms, 213.8, "2026-06-21 NGC 7000 Hindernisse");
    assert_time_close(ngc_obs.spans[0].from_ms, "2026-06-21T21:46:42Z", 60, "NGC 7000 Hindernisse Beginn");
    assert_time_close(ngc_obs.spans[0].to_ms, "2026-06-22T01:20:31Z", 60, "NGC 7000 Hindernisse Ende");

    // M 81 frei und gleich mit Hindernissen.
    let m81_free = sky.evaluate(M81, usable_free);
    assert_eq!(m81_free.spans.len(), 1);
    assert_usable_min(m81_free.usable_ms, 237.2, "2026-06-21 M 81 frei");
    let b = m81_free.best.unwrap();
    assert_close(b.altitude, 45.14, 0.1, "M 81 frei hoechster Stand");
    assert_angle_close(b.azimuth, 329.4, 0.3, "M 81 frei Azimut");
    assert_time_close(b.unix_ms, "2026-06-21T21:23:18Z", 180, "M 81 frei bester Zeitpunkt");
    assert_eq!(sky.evaluate(M81, usable_obstacles), m81_free);

    // M 42 und M 8 nicht nutzbar.
    for target in [M42, M8] {
        assert_eq!(sky.evaluate(target, usable_free).usable_ms, 0);
        assert_eq!(sky.evaluate(target, usable_obstacles).usable_ms, 0);
    }
}

#[test]
fn referenz_nacht_2026_09_10() {
    let site = site_50_10();

    let sky = NightSky::new("2026-09-10", site).unwrap();
    let night = sky.night();
    assert_eq!(night.kind, NightKind::Dark);
    assert_time_close(night.from_ms, "2026-09-10T19:38:44Z", 60, "2026-09-10 from_ms");
    assert_time_close(night.to_ms, "2026-09-11T02:55:35Z", 60, "2026-09-10 to_ms");
    assert_close(night.moon_illumination, 0.000_5, 0.005, "2026-09-10 Mondbeleuchtung");

    // M 42.
    let m42_free = sky.evaluate(M42, usable_free);
    assert_eq!(m42_free.spans.len(), 1);
    assert_usable_min(m42_free.usable_ms, 38.4, "2026-09-10 M 42");
    assert_time_close(m42_free.spans[0].from_ms, "2026-09-11T02:17:13Z", 60, "M 42 Beginn");
    assert_time_close(m42_free.spans[0].to_ms, "2026-09-11T02:55:35Z", 60, "M 42 Ende");
    let b = m42_free.best.unwrap();
    assert_close(b.altitude, 24.69, 0.1, "M 42 hoechster Stand");
    assert_angle_close(b.azimuth, 135.1, 0.3, "M 42 Azimut");
    assert_eq!(sky.evaluate(M42, usable_obstacles), m42_free);

    // M 31 frei und mit Hindernissen.
    let m31_free = sky.evaluate(M31, usable_free);
    assert_eq!(m31_free.spans.len(), 1);
    assert_usable_min(m31_free.usable_ms, 436.8, "2026-09-10 M 31 frei");
    let b = m31_free.best.unwrap();
    assert_close(b.altitude, 81.42, 0.1, "M 31 frei hoechster Stand");
    assert_time_close(b.unix_ms, "2026-09-11T00:43:00Z", 180, "M 31 frei bester Zeitpunkt");

    let m31_obs = sky.evaluate(M31, usable_obstacles);
    assert_eq!(m31_obs.spans.len(), 1);
    assert_usable_min(m31_obs.usable_ms, 392.7, "2026-09-10 M 31 Hindernisse");
    assert_time_close(m31_obs.spans[0].from_ms, "2026-09-10T20:22:54Z", 60, "M 31 Hindernisse Beginn");
    assert_time_close(m31_obs.spans[0].to_ms, "2026-09-11T02:55:35Z", 60, "M 31 Hindernisse Ende");

    // NGC 7000.
    let ngc_free = sky.evaluate(NGC7000, usable_free);
    assert_eq!(ngc_free.spans.len(), 1);
    assert_usable_min(ngc_free.usable_ms, 436.8, "2026-09-10 NGC 7000");
    let b = ngc_free.best.unwrap();
    assert_close(b.altitude, 84.43, 0.1, "NGC 7000 hoechster Stand");
    assert_time_close(b.unix_ms, "2026-09-10T20:59:00Z", 180, "NGC 7000 bester Zeitpunkt");
    assert_eq!(sky.evaluate(NGC7000, usable_obstacles), ngc_free);

    // M 81.
    let m81_free = sky.evaluate(M81, usable_free);
    assert_eq!(m81_free.spans.len(), 1);
    assert_usable_min(m81_free.usable_ms, 436.8, "2026-09-10 M 81");
    let b = m81_free.best.unwrap();
    assert_close(b.altitude, 40.81, 0.1, "M 81 hoechster Stand");
    assert_angle_close(b.azimuth, 27.2, 0.3, "M 81 Azimut");
    assert_time_close(b.unix_ms, "2026-09-11T02:55:35Z", 180, "M 81 bester Zeitpunkt");
    assert_eq!(sky.evaluate(M81, usable_obstacles), m81_free);
}

#[test]
fn referenz_jahr_2027() {
    let site = site_50_10();
    let year = YearSky::new("2027-01-01", 73, 5, site).unwrap();

    // Nach der verbindlichen Regel in year.rs (mindestens 80 % des besten Monats) liegt bei M 81
    // auch der Oktober mit 9,65 h über 80 % des Dezembers (0,8 · 11,88 h = 9,504 h).
    let cases: [(&str, Equatorial, [f64; 12], &[u8]); 4] = [
        ("M 42", M42, [6.31, 4.10, 1.53, 0.0, 0.0, 0.0, 0.0, 0.0, 1.15, 3.95, 6.30, 6.61], &[1, 11, 12]),
        (
            "M 31",
            M31,
            [5.92, 3.25, 0.77, 0.0, 0.0, 2.41, 2.93, 5.16, 7.66, 9.65, 10.22, 8.49],
            &[10, 11, 12],
        ),
        (
            "NGC 7000",
            NGC7000,
            [2.96, 1.95, 2.61, 3.28, 2.56, 4.07, 3.07, 5.16, 7.66, 8.06, 6.86, 5.09],
            &[9, 10, 11],
        ),
        (
            "M 81",
            M81,
            [11.49, 10.22, 8.53, 6.21, 2.77, 4.07, 3.07, 5.16, 7.66, 9.65, 11.14, 11.88],
            &[1, 2, 10, 11, 12],
        ),
    ];

    for (name, target, expected_months, expected_best) in cases {
        let curve = year.evaluate(target, usable_free);
        assert_eq!(curve.nights.len(), 73, "{name} Anzahl Naechte");
        for (m_idx, &exp_h) in expected_months.iter().enumerate() {
            let got = curve.months[m_idx].unwrap();
            assert_close(got, exp_h, 0.1, &format!("{name} Monat {}", m_idx + 1));
        }
        assert_eq!(curve.best_months.as_slice(), expected_best, "{name} beste Monate");
    }
}

#[test]
fn referenz_horizontrahmen() {
    let site = site_50_10();

    let check_epoch = |utc: &str, expected_gast: f64, points: &[(f64, f64, f64, f64)]| {
        let ms = utc_ms(utc);
        assert_angle_close(sidereal_time(julian_day(ms)), expected_gast, 0.01, &format!("{utc} GAST"));

        let frame = horizon_frame(ms, site);
        for &(az_deg, alt_deg, exp_ra, exp_dec) in points {
            let (sin_h, cos_h) = alt_deg.to_radians().sin_cos();
            let (sin_a, cos_a) = az_deg.to_radians().sin_cos();
            let v = [
                frame.north[0] * cos_h * cos_a + frame.east[0] * cos_h * sin_a + frame.up[0] * sin_h,
                frame.north[1] * cos_h * cos_a + frame.east[1] * cos_h * sin_a + frame.up[1] * sin_h,
                frame.north[2] * cos_h * cos_a + frame.east[2] * cos_h * sin_a + frame.up[2] * sin_h,
            ];
            let mut ra = v[1].atan2(v[0]).to_degrees().rem_euclid(360.0);
            if ra >= 360.0 {
                ra = 0.0;
            }
            let dec = v[2].atan2(v[0].hypot(v[1])).to_degrees();
            assert_angle_close(ra, exp_ra, 0.01, &format!("{utc} Az {az_deg}° h {alt_deg}° RA"));
            assert_close(dec, exp_dec, 0.01, &format!("{utc} Az {az_deg}° h {alt_deg}° Dec"));
        }
    };

    check_epoch(
        "2026-12-19T21:00:00Z",
        43.473_64,
        &[
            (0.0, 0.0, 233.226_7, 40.091_8),
            (90.0, 0.0, 143.125_6, 0.120_1),
            (180.0, 0.0, 53.226_7, -40.091_8),
            (270.0, 0.0, 323.125_6, -0.120_1),
            (135.0, 35.0, 88.603_7, 3.840_3),
            (300.0, 60.0, 3.256_2, 55.347_4),
        ],
    );

    check_epoch(
        "2026-07-01T23:30:00Z",
        272.530_28,
        &[
            (0.0, 0.0, 102.066_5, 40.029_6),
            (90.0, 0.0, 12.188_7, -0.145_5),
            (135.0, 35.0, 317.683_5, 3.736_7),
            (300.0, 60.0, 232.499_5, 55.590_3),
        ],
    );
}

#[test]
fn fenster_mit_dach_und_partition_sure_new() {
    let sky = NightSky::new("2026-12-19", site_50_10()).unwrap();

    // Südfenster (120° bis 250°) von 25° bis 29° (nach Marge 23° bis 31°) mit Dach.
    // M 42 erreicht 34,63° im Süden und läuft damit vor und nach dem höchsten Stand je einmal durch das Fenster.
    let mut sights = Vec::new();
    for sector in 12_u32..=24 {
        let az = (f64::from(sector) + 0.5) * SECTOR_DEG;
        for alt in [25.0, 26.0, 27.0, 28.0, 29.0] {
            sights.push(Sight { azimuth: az, altitude: alt });
        }
    }
    let roof_win = SkyWindow::learn(&sights, [DirectionChoice::Learned; DIRECTIONS], true, 20.0);

    let full_m42 = sky.evaluate(M42, usable_free);
    let culmination_ms = full_m42.best.unwrap().unix_ms;

    let sure = sky.evaluate(M42, |az, alt| roof_win.zone(az, alt) == Zone::Sure);
    let new = sky.evaluate(M42, |az, alt| roof_win.zone(az, alt) == Zone::New);
    let open = sky.evaluate(M42, |az, alt| roof_win.zone(az, alt) != Zone::Blocked);

    assert_eq!(sure.spans.len(), 2, "M 42 mit Dach muss zwei Zeiträume haben");
    assert!(sure.spans[0].to_ms < culmination_ms, "erster Zeitraum vor höchstem Stand");
    assert!(culmination_ms < sure.spans[1].from_ms, "zweiter Zeitraum nach höchstem Stand");
    assert!(new.usable_ms > 0);
    assert!(sure.usable_ms > 0);

    for s in &sure.spans {
        for n in &new.spans {
            assert!(
                s.to_ms <= n.from_ms || n.to_ms <= s.from_ms,
                "sure {s:?} und new {n:?} überschneiden sich"
            );
        }
    }
    let boundaries = 2 * (sure.spans.len() + new.spans.len()) as i64;
    let diff = (sure.usable_ms + new.usable_ms - open.usable_ms).abs();
    assert!(diff <= boundaries * 5_000, "Abweichung {diff} ms > {} ms", boundaries * 5_000);

    // Auch mit gemischten Nutzerangaben und teilweisem Sichtfenster bleiben sure und new disjunkt und ergänzen sich zu != Blocked.
    let mut partial_sights = Vec::new();
    for sector in 15_u32..=21 {
        let az = (f64::from(sector) + 0.5) * SECTOR_DEG;
        for alt in [25.0, 26.0, 27.0, 28.0, 29.0] {
            partial_sights.push(Sight { azimuth: az, altitude: alt });
        }
    }
    let mut choices = [DirectionChoice::Learned; DIRECTIONS];
    choices[2] = DirectionChoice::Free; // Ost
    choices[6] = DirectionChoice::Blocked; // West
    let mixed = SkyWindow::learn(&partial_sights, choices, true, 20.0);

    for (name, target) in [("M 42", M42), ("M 31", M31), ("NGC 7000", NGC7000), ("M 81", M81)] {
        let s_res = sky.evaluate(target, |az, alt| mixed.zone(az, alt) == Zone::Sure);
        let n_res = sky.evaluate(target, |az, alt| mixed.zone(az, alt) == Zone::New);
        let o_res = sky.evaluate(target, |az, alt| mixed.zone(az, alt) != Zone::Blocked);

        for s in &s_res.spans {
            for n in &n_res.spans {
                assert!(
                    s.to_ms <= n.from_ms || n.to_ms <= s.from_ms,
                    "{name}: sure {s:?} und new {n:?} überschneiden sich"
                );
            }
        }
        let max_tol = 5_000 * (2 * (s_res.spans.len() + n_res.spans.len()).max(1) as i64);
        let d = (s_res.usable_ms + n_res.usable_ms - o_res.usable_ms).abs();
        assert!(d <= max_tol, "{name}: Abweichung {d} ms > {max_tol} ms");
    }
}

#[test]
fn track_und_moon_track_gegen_astro_night() {
    let site = site_50_10();
    let sky = NightSky::new("2026-12-19", site).unwrap();
    let night = sky.night();
    let four_hours = 4 * 3_600 * 1_000;
    // Deutlich über das dunkle Fenster hinaus, dazu von Sonnenuntergang bis Sonnenaufgang. Beides geht nicht glatt auf.
    let ranges = [
        (night.from_ms - four_hours, night.to_ms + four_hours, 10 * 60 * 1_000),
        (night.twilight.sunset.unwrap(), night.twilight.sunrise.unwrap(), 15 * 60 * 1_000),
    ];
    for (from, to, step) in ranges {
        for (name, target) in [("M 42", M42), ("M 81", M81), ("M 31", M31)] {
            let track = sky.track(target, from, to, step);
            let moon = sky.moon_track(from, to, step);
            assert_eq!(track.len(), moon.len());
            for (index, (point, moon_point)) in track.iter().zip(&moon).enumerate() {
                let expected = if index == track.len() - 1 { to } else { from + index as i64 * step };
                assert_eq!(point.unix_ms, expected, "{name}, Punkt {index}");
                assert_eq!(moon_point.unix_ms, expected, "Mond, Punkt {index}");
                let reference = astro_night::sky_at(target, expected, Some(site));
                assert_close(point.altitude, reference.target_altitude.unwrap(), 0.01, name);
                assert_close(moon_point.altitude, reference.moon_altitude.unwrap(), 0.01, "Mond");
            }
        }
    }
}

#[test]
#[ignore]
fn geschwindigkeit_400_ziele_und_jahr() {
    let site = site_50_10();

    let mut targets = Vec::with_capacity(400);
    for i in 0..400_u32 {
        let ra = (f64::from(i) * 0.9) % 360.0;
        let dec = -25.0 + (f64::from(i % 20) / 19.0) * 110.0;
        targets.push(Equatorial { ra, dec });
    }

    let mut sights = Vec::new();
    for sector in 8_u32..32 {
        let az = (f64::from(sector) + 0.5) * SECTOR_DEG;
        for alt in [22.0, 30.0, 42.0, 55.0, 68.0] {
            sights.push(Sight { azimuth: az, altitude: alt });
        }
    }
    let mut choices = [DirectionChoice::Learned; DIRECTIONS];
    choices[0] = DirectionChoice::Blocked;
    choices[4] = DirectionChoice::Free;
    let window = SkyWindow::learn(&sights, choices, true, 20.0);

    let t_night_new = Instant::now();
    let sky = NightSky::new("2026-12-19", site).unwrap();
    let night_new_ms = t_night_new.elapsed().as_secs_f64() * 1_000.0;

    let t_eval = Instant::now();
    let mut sum_usable: i64 = 0;
    for &target in &targets {
        let res = sky.evaluate(black_box(target), usable_obstacles);
        sum_usable += res.usable_ms;
    }
    let eval_400_ms = t_eval.elapsed().as_secs_f64() * 1_000.0;

    let t_win = Instant::now();
    let mut sum_win: i64 = 0;
    for &target in &targets {
        let res = sky.evaluate(black_box(target), |az, alt| black_box(&window).zone(az, alt) == Zone::Sure);
        sum_win += res.usable_ms;
    }
    let eval_400_win_ms = t_win.elapsed().as_secs_f64() * 1_000.0;

    let t_year_new = Instant::now();
    let year = YearSky::new("2027-01-01", 73, 5, site).unwrap();
    let year_new_ms = t_year_new.elapsed().as_secs_f64() * 1_000.0;

    let t_year_eval = Instant::now();
    let curve_res = year.evaluate(black_box(M42), |az, alt| black_box(&window).zone(az, alt) == Zone::Sure);
    let year_eval_ms = t_year_eval.elapsed().as_secs_f64() * 1_000.0;

    println!(
        "NightSky::new: {night_new_ms:.2} ms | 400 x evaluate (billig): {eval_400_ms:.2} ms (Summe {} h) | 400 x evaluate (SkyWindow::zone): {eval_400_win_ms:.2} ms (Summe {} h)",
        black_box(sum_usable) / 3_600_000,
        black_box(sum_win) / 3_600_000
    );
    println!(
        "YearSky::new (73 Naechte): {year_new_ms:.2} ms | 1 x YearSky::evaluate (SkyWindow::zone): {year_eval_ms:.2} ms (beste Monate {:?})",
        black_box(curve_res.best_months)
    );
}
