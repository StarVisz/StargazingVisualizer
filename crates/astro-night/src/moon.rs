//! Position und Phase des Mondes.

use crate::coords::{Nutation, angular_separation, normalize_degrees, nutation};
use crate::sun::{SunApparent, sun_apparent};
use crate::time::julian_centuries_tt;
use crate::{Equatorial, Site, sidereal_time};

const EARTH_EQUATORIAL_RADIUS_KM: f64 = 6_378.14;
/// Verhältnis Polar- zu Äquatorradius der Erde (Abplattung f = 1 / 298,257 nach Meeus Kapitel 11).
const EARTH_POLAR_TO_EQUATORIAL: f64 = 1.0 - 1.0 / 298.257;
const KM_PER_AU: f64 = 149_597_870.7;

/// Geozentrische Position des Mondes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MoonPosition {
    /// Scheinbare Position, Äquator und Äquinoktium des Datums.
    pub equatorial: Equatorial,
    /// Abstand der Mittelpunkte von Erde und Mond in km.
    pub distance_km: f64,
}

/// Mondposition samt scheinbarer ekliptikaler Länge (für Phase und Zunehmend/Abnehmend).
#[derive(Debug, Clone, Copy)]
pub(crate) struct MoonState {
    pub position: MoonPosition,
    pub apparent_lon_deg: f64,
}

struct TermLR(i8, i8, i8, i8, i32, i32);
struct TermB(i8, i8, i8, i8, i32);

/// Vollständige Tafel 47.A (Meeus, 2. Aufl., S. 339–340): (D, M, M', F, Σl [10⁻⁶°], Σr [10⁻³ km]).
const TABLE_47_A: [TermLR; 60] = [
    TermLR(0, 0, 1, 0, 6_288_774, -20_905_355),
    TermLR(2, 0, -1, 0, 1_274_027, -3_699_111),
    TermLR(2, 0, 0, 0, 658_314, -2_955_968),
    TermLR(0, 0, 2, 0, 213_618, -569_925),
    TermLR(0, 1, 0, 0, -185_116, 48_888),
    TermLR(0, 0, 0, 2, -114_332, -3_149),
    TermLR(2, 0, -2, 0, 58_793, 246_158),
    TermLR(2, -1, -1, 0, 57_066, -152_138),
    TermLR(2, 0, 1, 0, 53_322, -170_733),
    TermLR(2, -1, 0, 0, 45_758, -204_586),
    TermLR(0, 1, -1, 0, -40_923, -129_620),
    TermLR(1, 0, 0, 0, -34_720, 108_743),
    TermLR(0, 1, 1, 0, -30_383, 104_755),
    TermLR(2, 0, 0, -2, 15_327, 10_321),
    TermLR(0, 0, 1, 2, -12_528, 0),
    TermLR(0, 0, 1, -2, 10_980, 79_661),
    TermLR(4, 0, -1, 0, 10_675, -34_782),
    TermLR(0, 0, 3, 0, 10_034, -23_210),
    TermLR(4, 0, -2, 0, 8_548, -21_636),
    TermLR(2, 1, -1, 0, -7_888, 24_208),
    TermLR(2, 1, 0, 0, -6_766, 30_824),
    TermLR(1, 0, -1, 0, -5_163, -8_379),
    TermLR(1, 1, 0, 0, 4_987, -16_675),
    TermLR(2, -1, 1, 0, 4_036, -12_831),
    TermLR(2, 0, 2, 0, 3_994, -10_445),
    TermLR(4, 0, 0, 0, 3_861, -11_650),
    TermLR(2, 0, -3, 0, 3_665, 14_403),
    TermLR(0, 1, -2, 0, -2_689, -7_003),
    TermLR(2, 0, -1, 2, -2_602, 0),
    TermLR(2, -1, -2, 0, 2_390, 10_056),
    TermLR(1, 0, 1, 0, -2_348, 6_322),
    TermLR(2, -2, 0, 0, 2_236, -9_884),
    TermLR(0, 1, 2, 0, -2_120, 5_751),
    TermLR(0, 2, 0, 0, -2_069, 0),
    TermLR(2, -2, -1, 0, 2_048, -4_950),
    TermLR(2, 0, 1, -2, -1_773, 4_130),
    TermLR(2, 0, 0, 2, -1_595, 0),
    TermLR(4, -1, -1, 0, 1_215, -3_958),
    TermLR(0, 0, 2, 2, -1_110, 0),
    TermLR(3, 0, -1, 0, -892, 3_258),
    TermLR(2, 1, 1, 0, -810, 2_616),
    TermLR(4, -1, -2, 0, 759, -1_897),
    TermLR(0, 2, -1, 0, -713, -2_117),
    TermLR(2, 2, -1, 0, -700, 2_354),
    TermLR(2, 1, -2, 0, 691, 0),
    TermLR(2, -1, 0, -2, 596, 0),
    TermLR(4, 0, 1, 0, 549, -1_423),
    TermLR(0, 0, 4, 0, 537, -1_117),
    TermLR(4, -1, 0, 0, 520, -1_571),
    TermLR(1, 0, -2, 0, -487, -1_739),
    TermLR(2, 1, 0, -2, -399, 0),
    TermLR(0, 0, 2, -2, -381, -4_421),
    TermLR(1, 1, 1, 0, 351, 0),
    TermLR(3, 0, -2, 0, -340, 0),
    TermLR(4, 0, -3, 0, 330, 0),
    TermLR(2, -1, 2, 0, 327, 0),
    TermLR(0, 2, 1, 0, -323, 1_165),
    TermLR(1, 1, -1, 0, 299, 0),
    TermLR(2, 0, 3, 0, 294, 0),
    TermLR(2, 0, -1, -2, 0, 8_752),
];

/// Vollständige Tafel 47.B (Meeus, 2. Aufl., S. 341): (D, M, M', F, Σb [10⁻⁶°]).
const TABLE_47_B: [TermB; 60] = [
    TermB(0, 0, 0, 1, 5_128_122),
    TermB(0, 0, 1, 1, 280_602),
    TermB(0, 0, 1, -1, 277_693),
    TermB(2, 0, 0, -1, 173_237),
    TermB(2, 0, -1, 1, 55_413),
    TermB(2, 0, -1, -1, 46_271),
    TermB(2, 0, 0, 1, 32_573),
    TermB(0, 0, 2, 1, 17_198),
    TermB(2, 0, 1, -1, 9_266),
    TermB(0, 0, 2, -1, 8_822),
    TermB(2, -1, 0, -1, 8_216),
    TermB(2, 0, -2, -1, 4_324),
    TermB(2, 0, 1, 1, 4_200),
    TermB(2, 1, 0, -1, -3_359),
    TermB(2, -1, -1, 1, 2_463),
    TermB(2, -1, 0, 1, 2_211),
    TermB(2, -1, -1, -1, 2_065),
    TermB(0, 1, -1, -1, -1_870),
    TermB(4, 0, -1, -1, 1_828),
    TermB(0, 1, 0, 1, -1_794),
    TermB(0, 0, 0, 3, -1_749),
    TermB(0, 1, -1, 1, -1_565),
    TermB(1, 0, 0, 1, -1_491),
    TermB(0, 1, 1, 1, -1_475),
    TermB(0, 1, 1, -1, -1_410),
    TermB(0, 1, 0, -1, -1_344),
    TermB(1, 0, 0, -1, -1_335),
    TermB(0, 0, 3, 1, 1_107),
    TermB(4, 0, 0, -1, 1_021),
    TermB(4, 0, -1, 1, 833),
    TermB(0, 0, 1, -3, 777),
    TermB(4, 0, -2, 1, 671),
    TermB(2, 0, 0, -3, 607),
    TermB(2, 0, 2, -1, 596),
    TermB(2, -1, 1, -1, 491),
    TermB(2, 0, -2, 1, -451),
    TermB(0, 0, 3, -1, 439),
    TermB(2, 0, 2, 1, 422),
    TermB(2, 0, -3, -1, 421),
    TermB(2, 1, -1, 1, -366),
    TermB(2, 1, 0, 1, -351),
    TermB(4, 0, 0, 1, 331),
    TermB(2, -1, 1, 1, 315),
    TermB(2, -2, 0, -1, 302),
    TermB(0, 0, 1, 3, -283),
    TermB(2, 1, 1, -1, -229),
    TermB(1, 1, 0, -1, 223),
    TermB(1, 1, 0, 1, 223),
    TermB(0, 1, -2, -1, -220),
    TermB(2, 1, -1, -1, -220),
    TermB(1, 0, 1, 1, -185),
    TermB(2, -1, -2, -1, 181),
    TermB(0, 1, 2, 1, -177),
    TermB(4, 0, -2, -1, 176),
    TermB(4, -1, -1, -1, 166),
    TermB(1, 0, 1, -1, -164),
    TermB(4, 0, 1, -1, 132),
    TermB(1, 0, -1, -1, -119),
    TermB(4, -1, 0, -1, 115),
    TermB(2, -2, 0, 1, 107),
];

/// Geozentrische Mondposition und scheinbare Länge zu `t_tt` bei bereits berechneter Nutation.
pub(crate) fn moon_state(t_tt: f64, nut: &Nutation) -> MoonState {
    // Grundargumente nach Meeus Formeln 47.1 bis 47.5 in Grad.
    let lp_deg = normalize_degrees(
        218.316_447_7
            + t_tt
                * (481_267.881_234_21
                    + t_tt * (-0.001_578_6 + t_tt * (1.0 / 538_841.0 - t_tt / 65_194_000.0))),
    );
    let d_deg = normalize_degrees(
        297.850_192_1
            + t_tt
                * (445_267.111_403_4
                    + t_tt * (-0.001_881_9 + t_tt * (1.0 / 545_868.0 - t_tt / 113_065_000.0))),
    );
    let m_deg = normalize_degrees(
        357.529_109_2 + t_tt * (35_999.050_290_9 + t_tt * (-0.000_153_6 + t_tt / 24_490_000.0)),
    );
    let mp_deg = normalize_degrees(
        134.963_396_4
            + t_tt
                * (477_198.867_505_5 + t_tt * (0.008_741_4 + t_tt * (1.0 / 69_699.0 - t_tt / 14_712_000.0))),
    );
    let f_deg = normalize_degrees(
        93.272_095_0
            + t_tt
                * (483_202.017_523_3
                    + t_tt * (-0.003_653_9 + t_tt * (-1.0 / 3_526_000.0 + t_tt / 863_310_000.0))),
    );

    // Zusatzargumente A1, A2, A3 und Exzentrizitätsfaktor E (Formel 47.6).
    let a1_rad = normalize_degrees(119.75 + 131.849 * t_tt).to_radians();
    let a2_rad = normalize_degrees(53.09 + 479_264.290 * t_tt).to_radians();
    let a3_rad = normalize_degrees(313.45 + 481_266.484 * t_tt).to_radians();
    let e = 1.0 - 0.002_516 * t_tt - 0.000_007_4 * t_tt * t_tt;
    let e2 = e * e;

    let lp_rad = lp_deg.to_radians();
    let d_rad = d_deg.to_radians();
    let m_rad = m_deg.to_radians();
    let mp_rad = mp_deg.to_radians();
    let f_rad = f_deg.to_radians();

    let mut sum_l = 0.0;
    let mut sum_r = 0.0;
    for term in &TABLE_47_A {
        let arg = f64::from(term.0) * d_rad
            + f64::from(term.1) * m_rad
            + f64::from(term.2) * mp_rad
            + f64::from(term.3) * f_rad;
        let factor = match term.1.unsigned_abs() {
            0 => 1.0,
            1 => e,
            _ => e2,
        };
        if term.5 == 0 {
            sum_l += factor * f64::from(term.4) * arg.sin();
        } else if term.4 == 0 {
            sum_r += factor * f64::from(term.5) * arg.cos();
        } else {
            let (s, c) = arg.sin_cos();
            sum_l += factor * f64::from(term.4) * s;
            sum_r += factor * f64::from(term.5) * c;
        }
    }
    sum_l += 3_958.0 * a1_rad.sin() + 1_962.0 * (lp_rad - f_rad).sin() + 318.0 * a2_rad.sin();

    let mut sum_b = 0.0;
    for term in &TABLE_47_B {
        let arg = f64::from(term.0) * d_rad
            + f64::from(term.1) * m_rad
            + f64::from(term.2) * mp_rad
            + f64::from(term.3) * f_rad;
        let factor = match term.1.unsigned_abs() {
            0 => 1.0,
            1 => e,
            _ => e2,
        };
        sum_b += factor * f64::from(term.4) * arg.sin();
    }
    sum_b += -2_235.0 * lp_rad.sin()
        + 382.0 * a3_rad.sin()
        + 175.0 * (a1_rad - f_rad).sin()
        + 175.0 * (a1_rad + f_rad).sin()
        + 127.0 * (lp_rad - mp_rad).sin()
        - 115.0 * (lp_rad + mp_rad).sin();

    let apparent_lon_deg = normalize_degrees(lp_deg + sum_l / 1_000_000.0 + nut.delta_psi_deg);
    let beta_deg = sum_b / 1_000_000.0;
    let distance_km = 385_000.56 + sum_r / 1_000.0;

    // Ekliptik -> Äquator mit wahrer Schiefe (Meeus Formeln 13.3 und 13.4).
    let (sin_lam, cos_lam) = apparent_lon_deg.to_radians().sin_cos();
    let (sin_bet, cos_bet) = beta_deg.to_radians().sin_cos();
    let (sin_eps, cos_eps) = nut.true_obliquity_deg.to_radians().sin_cos();

    let y = cos_bet * sin_lam * cos_eps - sin_bet * sin_eps;
    let x = cos_bet * cos_lam;
    let ra = normalize_degrees(y.atan2(x).to_degrees());
    let sin_dec = sin_bet * cos_eps + cos_bet * sin_eps * sin_lam;
    let dec = sin_dec.atan2(x.hypot(y)).to_degrees();

    MoonState { position: MoonPosition { equatorial: Equatorial { ra, dec }, distance_km }, apparent_lon_deg }
}

/// Geozentrische Position des Mondes zum Julianischen Datum (UT).
///
/// Meeus Kapitel 47 mit den vollständigen Tafeln 47.A und 47.B (je 60 Terme), Nutation in Länge (Kapitel 22) und
/// wahrer Schiefe der Ekliptik. Intern wird mit TT = UT + 69,2 s gerechnet.
/// Beispiel 47.a: 1992-04-12 0h TD ergibt RA 134,688 470°, Dec 13,768 368°, Abstand 368.409,7 km.
pub fn moon_position(jd_ut: f64) -> MoonPosition {
    let t_tt = julian_centuries_tt(jd_ut);
    let nut = nutation(t_tt);
    moon_state(t_tt, &nut).position
}

/// Topozentrische Mondposition bei bekannter scheinbarer Greenwich-Sternzeit (Meeus Kapitel 11 und 40).
pub(crate) fn moon_topocentric_with_gst(moon: &MoonPosition, gst_deg: f64, site: Site) -> Equatorial {
    let lat_rad = site.latitude.to_radians();
    // Reduzierte Breite u über atan2 statt tan, damit ±90° ohne Singularität bleibt (Höhe 0 m).
    let u = (EARTH_POLAR_TO_EQUATORIAL * lat_rad.sin()).atan2(lat_rad.cos());
    let (sin_u, cos_u) = u.sin_cos();
    let rho_sin_phi = EARTH_POLAR_TO_EQUATORIAL * sin_u;
    let rho_cos_phi = cos_u;

    let sin_pi = EARTH_EQUATORIAL_RADIUS_KM / moon.distance_km;
    let hour_angle = (gst_deg + site.longitude - moon.equatorial.ra).to_radians();
    let (sin_h, cos_h) = hour_angle.sin_cos();
    let (sin_dec, cos_dec) = moon.equatorial.dec.to_radians().sin_cos();

    // Formeln 40.2 und 40.3 in Vektorform (äquivalent und ohne Pol-Singularität).
    let tx = cos_dec - rho_cos_phi * sin_pi * cos_h;
    let ty = -rho_cos_phi * sin_pi * sin_h;
    let tz = sin_dec - rho_sin_phi * sin_pi;

    Equatorial {
        ra: normalize_degrees(moon.equatorial.ra + ty.atan2(tx).to_degrees()),
        dec: tz.atan2(tx.hypot(ty)).to_degrees(),
    }
}

/// Topozentrische Position des Mondes für einen Ort (Parallaxe nach Meeus Kapitel 40, Höhe über dem Meer 0 m).
/// Der Mond steht von der Erdoberfläche aus gesehen bis zu etwa 1° tiefer als vom Erdmittelpunkt.
pub fn moon_topocentric(moon: &MoonPosition, jd_ut: f64, site: Site) -> Equatorial {
    let gst = sidereal_time(jd_ut);
    moon_topocentric_with_gst(moon, gst, site)
}

/// Beleuchteter Anteil und Zunehmend-Flag aus bereits berechneter Sonne und Mond (Meeus Kapitel 48).
pub(crate) fn moon_illumination_from(sun: &SunApparent, moon: &MoonState) -> (f64, bool) {
    // Geozentrische Elongation ψ (Formel 48.2, numerisch stabil über angular_separation).
    let psi_rad = angular_separation(sun.equatorial, moon.position.equatorial).to_radians();
    let (sin_psi, cos_psi) = psi_rad.sin_cos();

    // Phasenwinkel i (Formel 48.3) und beleuchteter Anteil k (Formel 48.1).
    let r_km = sun.distance_au * KM_PER_AU;
    let phase_angle = (r_km * sin_psi).atan2(moon.position.distance_km - r_km * cos_psi);
    let illuminated = 0.5 * (1.0 + phase_angle.cos());

    let elongation_lon = normalize_degrees(moon.apparent_lon_deg - sun.apparent_lon_deg);
    let waxing = elongation_lon < 180.0;
    (illuminated, waxing)
}

/// Beleuchteter Anteil der Mondscheibe (0 bis 1) und ob der Mond zunimmt.
///
/// Meeus Kapitel 48: Phasenwinkel aus der geozentrischen Elongation von Sonne und Mond. Zunehmend heißt, dass die
/// ekliptikale Länge des Mondes weniger als 180° östlich der Sonne liegt (Neumond bis Vollmond).
/// Beispiel 48.a: 1992-04-12 0h TD ergibt 0,6786.
pub fn moon_illumination(jd_ut: f64) -> (f64, bool) {
    let t_tt = julian_centuries_tt(jd_ut);
    let nut = nutation(t_tt);
    let sun = sun_apparent(t_tt);
    let moon = moon_state(t_tt, &nut);
    moon_illumination_from(&sun, &moon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::horizontal;
    use crate::time::{DELTA_T_SECONDS, SECONDS_PER_DAY};
    use std::collections::HashSet;

    fn jd_ut_from_td(utc_as_td: &str) -> f64 {
        crate::julian_day(crate::parse_utc(utc_as_td).unwrap()) - DELTA_T_SECONDS / SECONDS_PER_DAY
    }

    #[test]
    fn tafeln_konsistenz() {
        let mut seen_a = HashSet::new();
        for term in &TABLE_47_A {
            assert!(term.1.unsigned_abs() <= 2);
            assert_eq!(term.3 & 1, 0, "F in Tafel 47.A muss gerade sein");
            assert!(seen_a.insert((term.0, term.1, term.2, term.3)));
        }

        let mut seen_b = HashSet::new();
        for term in &TABLE_47_B {
            assert!(term.1.unsigned_abs() <= 2);
            assert_ne!(term.3 & 1, 0, "F in Tafel 47.B muss ungerade sein");
            assert!(seen_b.insert((term.0, term.1, term.2, term.3)));
        }
    }

    #[test]
    fn meeus_beispiele_47a_und_48a() {
        let jd_ut = jd_ut_from_td("1992-04-12T00:00:00Z");
        let pos = moon_position(jd_ut);
        assert!((pos.equatorial.ra - 134.688_470).abs() < 0.005);
        assert!((pos.equatorial.dec - 13.768_368).abs() < 0.005);
        assert!((pos.distance_km - 368_409.7).abs() < 20.0);

        let (k, waxing) = moon_illumination(jd_ut);
        assert!((k - 0.678_6).abs() < 0.005);
        assert!(waxing);
    }

    #[test]
    fn topozentrische_parallaxe_senkt_mondhoehe() {
        let site = Site::new(50.0, 10.0).unwrap();
        let jd = crate::julian_day(crate::parse_utc("2026-01-03T20:00:00Z").unwrap());
        let geo = moon_position(jd);
        let topo = moon_topocentric(&geo, jd, site);
        let alt_geo = horizontal(geo.equatorial, jd, site).altitude;
        let alt_topo = horizontal(topo, jd, site).altitude;
        let diff = alt_geo - alt_topo;
        assert!(diff > 0.5 && diff < 1.1, "erwartete Parallaxe zwischen 0,5° und 1,1°, war {diff}°");
    }

    #[test]
    fn mond_nan_ohne_panik() {
        let pos = moon_position(f64::NAN);
        assert!(pos.equatorial.ra.is_nan() && pos.distance_km.is_nan());
        let (k, _) = moon_illumination(f64::NAN);
        assert!(k.is_nan());
    }
}
