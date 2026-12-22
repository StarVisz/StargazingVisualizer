//! Sichtfenster eines Standorts: wohin der Himmel frei ist, gelernt aus eigenen Aufnahmen.
//!
//! Der Nutzer plant am PC und kann Haus und Bäume nicht ausmessen. Jede Aufnahme beweist aber, dass der Himmel in ihrer
//! Richtung und Höhe frei war. Wo noch keine war, ist nichts bewiesen: Das ist „neu“, nicht „verdeckt“.

use serde::{Deserialize, Serialize};

/// Abschnitte rundum: Abschnitt `i` reicht von `i · 10°` bis unter `(i + 1) · 10°`, ab Nord über Ost.
pub const SECTORS: usize = 36;
pub const SECTOR_DEG: f64 = 10.0;
/// Himmelsrichtungen, zu denen der Nutzer etwas sagen kann: N, NO, O, SO, S, SW, W, NW.
pub const DIRECTIONS: usize = 8;
/// Ab weniger Aufnahmen gilt ein Abschnitt nicht als gesehen.
pub const MIN_FRAMES: u32 = 5;
/// So weit über und unter der letzten Aufnahme gilt der Himmel noch als sicher frei.
pub const MARGIN_DEG: f64 = 2.0;
/// Sagt der Nutzer „frei“, ohne dass es Aufnahmen gibt, plant die App dort erst ab dieser Höhe.
pub const FREE_FROM_DEG: f64 = 25.0;

/// Richtung einer Aufnahme über dem Horizont.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sight {
    pub azimuth: f64,
    pub altitude: f64,
}

/// Was der Nutzer über eine Himmelsrichtung sagt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DirectionChoice {
    /// Nichts, es zählen nur die Aufnahmen.
    #[default]
    Learned,
    Free,
    /// Außerhalb der eigenen Aufnahmen ist dort nichts zu sehen.
    Blocked,
}

/// Urteil über eine Stelle am Himmel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    /// Nachweislich oder nach Angabe des Nutzers frei.
    Sure,
    /// Dorthin ging noch nie eine Aufnahme.
    New,
    /// Zu tief, verdeckt oder vom Dach abgeschnitten.
    Blocked,
}

/// Gesehener Bereich eines Abschnitts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SeenSector {
    pub low: f64,
    pub high: f64,
    /// 0: selbst ohne genug Aufnahmen, aber zwischen zwei gesehenen Nachbarn ergänzt.
    pub frames: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SkyWindow {
    seen: [Option<SeenSector>; SECTORS],
    choices: [DirectionChoice; DIRECTIONS],
    roof: bool,
    min_altitude: f64,
    /// Höchste obere Kante aller gesehenen Abschnitte plus Marge, oder 90° ohne gesehenen Abschnitt.
    roof_limit: f64,
}

fn normalize_azimuth(azimuth: f64) -> f64 {
    let az = azimuth.rem_euclid(360.0);
    if az >= 360.0 { 0.0 } else { az }
}

fn direction_index(az: f64) -> usize {
    let shifted = az + 22.5;
    let wrapped = if shifted >= 360.0 { shifted - 360.0 } else { shifted };
    ((wrapped / 45.0) as usize) % DIRECTIONS
}

impl SkyWindow {
    /// Lernt das Fenster aus den Richtungen bisheriger Aufnahmen. `roof`: Über dem Standort ist ein Dach,
    /// höher als bisher fotografiert geht es nicht. Unbrauchbare Richtungen (NaN, Höhe außerhalb 0° bis 90°) zählen nicht.
    pub fn learn(
        sights: &[Sight],
        choices: [DirectionChoice; DIRECTIONS],
        roof: bool,
        min_altitude: f64,
    ) -> SkyWindow {
        let mut buckets: [Vec<f64>; SECTORS] = std::array::from_fn(|_| Vec::new());
        for sight in sights {
            if !sight.azimuth.is_finite()
                || !sight.altitude.is_finite()
                || !(0.0..=90.0).contains(&sight.altitude)
            {
                continue;
            }
            let az = normalize_azimuth(sight.azimuth);
            let sector = ((az / SECTOR_DEG) as usize).min(SECTORS - 1);
            buckets[sector].push(sight.altitude);
        }

        let mut raw_seen: [Option<SeenSector>; SECTORS] = [None; SECTORS];
        for (alts, slot) in buckets.iter_mut().zip(&mut raw_seen) {
            let n = alts.len();
            if n < MIN_FRAMES as usize {
                continue;
            }
            alts.sort_by(f64::total_cmp);
            let rank = (n / 10).min(9);
            let frames = u32::try_from(n).unwrap_or(u32::MAX);
            *slot = Some(SeenSector { low: alts[rank], high: alts[n - 1 - rank], frames });
        }

        let mut seen = raw_seen;
        for (i, slot) in seen.iter_mut().enumerate() {
            if raw_seen[i].is_none() {
                let prev = raw_seen[(i + SECTORS - 1) % SECTORS];
                let next = raw_seen[(i + 1) % SECTORS];
                if let (Some(a), Some(b)) = (prev, next) {
                    *slot = Some(SeenSector {
                        low: 0.5 * (a.low + b.low),
                        high: 0.5 * (a.high + b.high),
                        frames: 0,
                    });
                }
            }
        }

        let roof_limit = seen
            .iter()
            .flatten()
            .map(|s| s.high)
            .reduce(f64::max)
            .map_or(90.0, |h| h + MARGIN_DEG);

        SkyWindow { seen, choices, roof, min_altitude, roof_limit }
    }

    pub fn sectors(&self) -> &[Option<SeenSector>; SECTORS] {
        &self.seen
    }

    fn sector_edges(&self, sector: usize, cur: SeenSector, az: f64) -> (f64, f64) {
        let offset = az - (sector as f64) * SECTOR_DEG;
        let delta = offset - 0.5 * SECTOR_DEG;
        let (raw_low, raw_high) = if delta >= 0.0 {
            let next_idx = if sector + 1 == SECTORS { 0 } else { sector + 1 };
            if let Some(next) = self.seen[next_idx] {
                let t = (delta / SECTOR_DEG).clamp(0.0, 0.5);
                (cur.low + (next.low - cur.low) * t, cur.high + (next.high - cur.high) * t)
            } else {
                (cur.low, cur.high)
            }
        } else {
            let prev_idx = if sector == 0 { SECTORS - 1 } else { sector - 1 };
            if let Some(prev) = self.seen[prev_idx] {
                let t = (-delta / SECTOR_DEG).clamp(0.0, 0.5);
                (cur.low + (prev.low - cur.low) * t, cur.high + (prev.high - cur.high) * t)
            } else {
                (cur.low, cur.high)
            }
        };
        (raw_low - MARGIN_DEG, raw_high + MARGIN_DEG)
    }

    fn choice_zone(&self, az: f64, altitude: f64) -> Zone {
        match self.choices[direction_index(az)] {
            DirectionChoice::Learned => Zone::New,
            DirectionChoice::Blocked => Zone::Blocked,
            DirectionChoice::Free => {
                if altitude >= FREE_FROM_DEG {
                    Zone::Sure
                } else {
                    Zone::New
                }
            }
        }
    }

    /// Urteil über eine Stelle. Ungültige Werte: `Blocked`.
    pub fn zone(&self, azimuth: f64, altitude: f64) -> Zone {
        if !azimuth.is_finite()
            || !altitude.is_finite()
            || !self.min_altitude.is_finite()
            || altitude > 90.0
            || altitude < self.min_altitude
            || altitude < 0.0
        {
            return Zone::Blocked;
        }

        let az = if (0.0..360.0).contains(&azimuth) { azimuth } else { normalize_azimuth(azimuth) };
        let sector = ((az / SECTOR_DEG) as usize).min(SECTORS - 1);

        if let Some(cur) = self.seen[sector] {
            let (low, high) = self.sector_edges(sector, cur, az);
            if altitude > high {
                if self.roof { Zone::Blocked } else { Zone::Sure }
            } else if altitude >= low {
                Zone::Sure
            } else {
                self.choice_zone(az, altitude)
            }
        } else if self.roof && altitude > self.roof_limit {
            Zone::Blocked
        } else {
            self.choice_zone(az, altitude)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_sector(sights: &mut Vec<Sight>, sector: usize, low: f64, high: f64, count: usize) {
        let az = (sector as f64 + 0.5) * SECTOR_DEG;
        for i in 0..count {
            let alt = if count <= 1 {
                low
            } else {
                low + (high - low) * (i as f64) / ((count - 1) as f64)
            };
            sights.push(Sight { azimuth: az, altitude: alt });
        }
    }

    #[test]
    fn leeres_fenster() {
        for roof in [false, true] {
            let win = SkyWindow::learn(&[], [DirectionChoice::Learned; DIRECTIONS], roof, 20.0);
            assert!(win.sectors().iter().all(Option::is_none));
            assert_eq!(win.zone(0.0, 19.9), Zone::Blocked);
            assert_eq!(win.zone(180.0, 20.0), Zone::New);
            assert_eq!(win.zone(270.0, 89.0), Zone::New);
            assert_eq!(win.zone(270.0, 90.0), Zone::New);
            assert_eq!(win.zone(270.0, 90.1), Zone::Blocked);
        }
    }

    #[test]
    fn einzelner_abschnitt_mit_und_ohne_dach() {
        let mut sights = Vec::new();
        push_sector(&mut sights, 18, 30.0, 60.0, 5); // 180°..190°, Mitte 185°

        let open = SkyWindow::learn(&sights, [DirectionChoice::Learned; DIRECTIONS], false, 20.0);
        let roof = SkyWindow::learn(&sights, [DirectionChoice::Learned; DIRECTIONS], true, 20.0);

        let sec = open.sectors()[18].unwrap();
        assert!((sec.low - 30.0).abs() < 1e-12);
        assert!((sec.high - 60.0).abs() < 1e-12);
        assert_eq!(sec.frames, 5);

        // Im gesehenen Abschnitt: Kanten nach Marge 28° bis 62°.
        assert_eq!(open.zone(185.0, 19.9), Zone::Blocked);
        assert_eq!(open.zone(185.0, 27.9), Zone::New);
        assert_eq!(open.zone(185.0, 28.0), Zone::Sure);
        assert_eq!(open.zone(185.0, 45.0), Zone::Sure);
        assert_eq!(open.zone(185.0, 62.0), Zone::Sure);
        assert_eq!(open.zone(185.0, 62.1), Zone::Sure);
        assert_eq!(open.zone(185.0, 89.0), Zone::Sure);

        assert_eq!(roof.zone(185.0, 27.9), Zone::New);
        assert_eq!(roof.zone(185.0, 28.0), Zone::Sure);
        assert_eq!(roof.zone(185.0, 62.0), Zone::Sure);
        assert_eq!(roof.zone(185.0, 62.1), Zone::Blocked);
        assert_eq!(roof.zone(185.0, 89.0), Zone::Blocked);

        // Im nicht gesehenen Abschnitt: ohne Dach alles New, mit Dach über max(high) + Marge = 62° Blocked.
        assert_eq!(open.zone(95.0, 62.1), Zone::New);
        assert_eq!(open.zone(95.0, 85.0), Zone::New);
        assert_eq!(roof.zone(95.0, 62.0), Zone::New);
        assert_eq!(roof.zone(95.0, 62.1), Zone::Blocked);
    }

    #[test]
    fn rang_statt_extremwert_und_mindestzahl() {
        // 4 brauchbare Aufnahmen + unbrauchbare -> nicht gesehen; 5 -> gesehen.
        let mut four = vec![
            Sight { azimuth: 15.0, altitude: 30.0 },
            Sight { azimuth: 15.0, altitude: 40.0 },
            Sight { azimuth: 15.0, altitude: 50.0 },
            Sight { azimuth: 15.0, altitude: 60.0 },
            Sight { azimuth: f64::NAN, altitude: 45.0 },
            Sight { azimuth: 15.0, altitude: f64::NAN },
            Sight { azimuth: 15.0, altitude: -0.1 },
            Sight { azimuth: 15.0, altitude: 90.1 },
        ];
        let w4 = SkyWindow::learn(&four, [DirectionChoice::Learned; DIRECTIONS], false, 20.0);
        assert!(w4.sectors()[1].is_none());

        four.push(Sight { azimuth: 15.0, altitude: 70.0 });
        let w5 = SkyWindow::learn(&four, [DirectionChoice::Learned; DIRECTIONS], false, 20.0);
        let s5 = w5.sectors()[1].unwrap();
        assert_eq!(s5.frames, 5);
        assert!((s5.low - 30.0).abs() < 1e-12);
        assert!((s5.high - 70.0).abs() < 1e-12);

        // 100 Aufnahmen, eine davon bei 5° (Ausreißer): Rang 9 statt Rang 0.
        let mut hundred = Vec::with_capacity(100);
        hundred.push(Sight { azimuth: 185.0, altitude: 5.0 });
        for _ in 0..8 {
            hundred.push(Sight { azimuth: 185.0, altitude: 25.0 });
        }
        hundred.push(Sight { azimuth: 185.0, altitude: 30.0 });
        for _ in 0..80 {
            hundred.push(Sight { azimuth: 185.0, altitude: 45.0 });
        }
        hundred.push(Sight { azimuth: 185.0, altitude: 65.0 });
        for _ in 0..8 {
            hundred.push(Sight { azimuth: 185.0, altitude: 70.0 });
        }
        hundred.push(Sight { azimuth: 185.0, altitude: 88.0 });
        assert_eq!(hundred.len(), 100);

        let w100 = SkyWindow::learn(&hundred, [DirectionChoice::Learned; DIRECTIONS], true, 10.0);
        let s100 = w100.sectors()[18].unwrap();
        assert_eq!(s100.frames, 100);
        assert!((s100.low - 30.0).abs() < 1e-12);
        assert!((s100.high - 65.0).abs() < 1e-12);
        // Der Ausreißer bei 5° macht 20° nicht zu Sure.
        assert_eq!(w100.zone(185.0, 20.0), Zone::New);
        assert_eq!(w100.zone(185.0, 28.0), Zone::Sure);
        assert_eq!(w100.zone(185.0, 67.0), Zone::Sure);
        assert_eq!(w100.zone(185.0, 67.1), Zone::Blocked);

        // 200 Aufnahmen: Rang bleibt bei 9 gedeckelt (min(9, n / 10)).
        let mut two_hundred = Vec::with_capacity(200);
        for _ in 0..9 {
            two_hundred.push(Sight { azimuth: 5.0, altitude: 12.0 });
        }
        two_hundred.push(Sight { azimuth: 5.0, altitude: 32.0 });
        for _ in 0..180 {
            two_hundred.push(Sight { azimuth: 5.0, altitude: 50.0 });
        }
        two_hundred.push(Sight { azimuth: 5.0, altitude: 72.0 });
        for _ in 0..9 {
            two_hundred.push(Sight { azimuth: 5.0, altitude: 89.0 });
        }
        let w200 = SkyWindow::learn(&two_hundred, [DirectionChoice::Learned; DIRECTIONS], false, 10.0);
        let s200 = w200.sectors()[0].unwrap();
        assert_eq!(s200.frames, 200);
        assert!((s200.low - 32.0).abs() < 1e-12);
        assert!((s200.high - 72.0).abs() < 1e-12);
    }

    #[test]
    fn luecken_von_einem_und_zwei_abschnitten_auch_bei_nord() {
        // Eine Lücke mitten im Kreis (10 und 12 gesehen -> 11 ergänzt), zwei Lücken (5 und 8 -> 6, 7 offen),
        // eine Lücke bei Nord (35 und 1 gesehen -> 0 ergänzt).
        let mut sights = Vec::new();
        push_sector(&mut sights, 10, 20.0, 50.0, 5);
        push_sector(&mut sights, 12, 40.0, 70.0, 5);
        push_sector(&mut sights, 5, 25.0, 55.0, 5);
        push_sector(&mut sights, 8, 35.0, 65.0, 5);
        push_sector(&mut sights, 35, 20.0, 60.0, 5);
        push_sector(&mut sights, 1, 30.0, 80.0, 5);

        let win = SkyWindow::learn(&sights, [DirectionChoice::Learned; DIRECTIONS], true, 10.0);
        let s11 = win.sectors()[11].unwrap();
        assert_eq!(s11.frames, 0);
        assert!((s11.low - 30.0).abs() < 1e-12);
        assert!((s11.high - 60.0).abs() < 1e-12);

        assert!(win.sectors()[6].is_none());
        assert!(win.sectors()[7].is_none());

        let s0 = win.sectors()[0].unwrap();
        assert_eq!(s0.frames, 0);
        assert!((s0.low - 25.0).abs() < 1e-12);
        assert!((s0.high - 70.0).abs() < 1e-12);

        // Zwei Lücken über Nord (34 und 1 gesehen -> 35 und 0 bleiben offen).
        let mut north_gap2 = Vec::new();
        push_sector(&mut north_gap2, 34, 20.0, 60.0, 5);
        push_sector(&mut north_gap2, 1, 30.0, 80.0, 5);
        let w_gap2 = SkyWindow::learn(&north_gap2, [DirectionChoice::Learned; DIRECTIONS], false, 10.0);
        assert!(w_gap2.sectors()[35].is_none());
        assert!(w_gap2.sectors()[0].is_none());
    }

    #[test]
    fn kanten_mitte_grenze_halber_weg_und_nord() {
        // Sektor 0: low 20, high 60; Sektor 1: low 40, high 80; Sektor 35 und 2 ungesehen.
        let mut sights = Vec::new();
        push_sector(&mut sights, 0, 20.0, 60.0, 5);
        push_sector(&mut sights, 1, 40.0, 80.0, 5);
        let win = SkyWindow::learn(&sights, [DirectionChoice::Learned; DIRECTIONS], true, 0.0);

        let check = |az: f64, exp_low: f64, exp_high: f64| {
            assert_eq!(win.zone(az, exp_low - 0.1), Zone::New, "az {az} unter low");
            assert_eq!(win.zone(az, exp_low), Zone::Sure, "az {az} auf low");
            assert_eq!(win.zone(az, exp_high), Zone::Sure, "az {az} auf high");
            assert_eq!(win.zone(az, exp_high + 0.1), Zone::Blocked, "az {az} ueber high");
        };

        // Neben nicht gesehenem Sektor 35: eigener Wert von Sektor 0 (18..62).
        check(0.0, 18.0, 62.0);
        check(2.5, 18.0, 62.0);
        // Mitte von Sektor 0.
        check(5.0, 18.0, 62.0);
        // Halber Weg Mitte 0 -> Grenze 10° (t = 0,25 -> raw 25..65 -> 23..67).
        check(7.5, 23.0, 67.0);
        // Grenze 10° (t = 0,5 -> raw 30..70 -> 28..72).
        check(10.0, 28.0, 72.0);
        // Halber Weg Grenze 10° -> Mitte 1 (t = 0,25 -> raw 35..75 -> 33..77).
        check(12.5, 33.0, 77.0);
        // Mitte von Sektor 1.
        check(15.0, 38.0, 82.0);
        // Neben nicht gesehenem Sektor 2: eigener Wert von Sektor 1 (38..82).
        check(17.5, 38.0, 82.0);
        check(19.9, 38.0, 82.0);

        // Über Nord hinweg: Sektor 35 (20..60) und Sektor 0 (40..80).
        let mut north_sights = Vec::new();
        push_sector(&mut north_sights, 35, 20.0, 60.0, 5);
        push_sector(&mut north_sights, 0, 40.0, 80.0, 5);
        let wn = SkyWindow::learn(&north_sights, [DirectionChoice::Learned; DIRECTIONS], true, 0.0);

        assert_eq!(wn.zone(355.0, 18.0), Zone::Sure);
        assert_eq!(wn.zone(355.0, 17.9), Zone::New);
        assert_eq!(wn.zone(357.5, 23.0), Zone::Sure);
        assert_eq!(wn.zone(357.5, 22.9), Zone::New);
        assert_eq!(wn.zone(0.0, 28.0), Zone::Sure);
        assert_eq!(wn.zone(0.0, 27.9), Zone::New);
        assert_eq!(wn.zone(0.0, 72.0), Zone::Sure);
        assert_eq!(wn.zone(0.0, 72.1), Zone::Blocked);
        assert_eq!(wn.zone(2.5, 33.0), Zone::Sure);
        assert_eq!(wn.zone(2.5, 32.9), Zone::New);
        assert_eq!(wn.zone(5.0, 38.0), Zone::Sure);
        assert_eq!(wn.zone(5.0, 37.9), Zone::New);
    }

    #[test]
    fn nutzerangaben_ueber_in_und_unter_dem_fenster() {
        // Sektor 18 (Süd, 185°) gesehen: low 40, high 60 (Kanten 38..62). Sektor 9 (Ost, 95°) ungesehen.
        let mut sights = Vec::new();
        push_sector(&mut sights, 18, 40.0, 60.0, 5);

        for choice in [DirectionChoice::Learned, DirectionChoice::Free, DirectionChoice::Blocked] {
            let choices = [choice; DIRECTIONS];
            let open = SkyWindow::learn(&sights, choices, false, 10.0);
            let roof = SkyWindow::learn(&sights, choices, true, 10.0);

            // Im gesehenen Fenster (50°): immer Sure.
            assert_eq!(open.zone(185.0, 50.0), Zone::Sure);
            assert_eq!(roof.zone(185.0, 50.0), Zone::Sure);

            // Über dem gesehenen Fenster (70°): ohne Dach Sure, mit Dach Blocked.
            assert_eq!(open.zone(185.0, 70.0), Zone::Sure);
            assert_eq!(roof.zone(185.0, 70.0), Zone::Blocked);

            // Unter dem gesehenen Fenster (30° >= FREE_FROM_DEG, 20° < FREE_FROM_DEG).
            let exp_above_free = match choice {
                DirectionChoice::Learned => Zone::New,
                DirectionChoice::Free => Zone::Sure,
                DirectionChoice::Blocked => Zone::Blocked,
            };
            let exp_below_free = match choice {
                DirectionChoice::Learned => Zone::New,
                DirectionChoice::Free => Zone::New,
                DirectionChoice::Blocked => Zone::Blocked,
            };
            for w in [&open, &roof] {
                assert_eq!(w.zone(185.0, 30.0), exp_above_free);
                assert_eq!(w.zone(185.0, FREE_FROM_DEG), exp_above_free);
                assert_eq!(w.zone(185.0, FREE_FROM_DEG - 0.1), exp_below_free);
                assert_eq!(w.zone(185.0, 20.0), exp_below_free);
            }

            // Nicht gesehener Abschnitt (95°): mit Dach über 62° immer Blocked, sonst nach Angabe.
            assert_eq!(open.zone(95.0, 70.0), exp_above_free);
            assert_eq!(roof.zone(95.0, 70.0), Zone::Blocked);
            assert_eq!(roof.zone(95.0, 62.0), exp_above_free);
            assert_eq!(roof.zone(95.0, 20.0), exp_below_free);
        }
    }

    #[test]
    fn acht_richtungen_grenzen() {
        // Jede zweite Richtung abwechselnd Free / Blocked; Test bei 30° (>= FREE_FROM_DEG).
        let choices = [
            DirectionChoice::Free,    // 0: N  (337,5° bis unter 22,5°)
            DirectionChoice::Blocked, // 1: NO (22,5° bis unter 67,5°)
            DirectionChoice::Free,    // 2: O  (67,5° bis unter 112,5°)
            DirectionChoice::Blocked, // 3: SO (112,5° bis unter 157,5°)
            DirectionChoice::Free,    // 4: S  (157,5° bis unter 202,5°)
            DirectionChoice::Blocked, // 5: SW (202,5° bis unter 247,5°)
            DirectionChoice::Free,    // 6: W  (247,5° bis unter 292,5°)
            DirectionChoice::Blocked, // 7: NW (292,5° bis unter 337,5°)
        ];
        let win = SkyWindow::learn(&[], choices, false, 10.0);

        assert_eq!(win.zone(0.0, 30.0), Zone::Sure);
        assert_eq!(win.zone(22.4, 30.0), Zone::Sure);
        assert_eq!(win.zone(22.5, 30.0), Zone::Blocked);
        assert_eq!(win.zone(67.4, 30.0), Zone::Blocked);
        assert_eq!(win.zone(67.5, 30.0), Zone::Sure);
        assert_eq!(win.zone(112.4, 30.0), Zone::Sure);
        assert_eq!(win.zone(112.5, 30.0), Zone::Blocked);
        assert_eq!(win.zone(157.4, 30.0), Zone::Blocked);
        assert_eq!(win.zone(157.5, 30.0), Zone::Sure);
        assert_eq!(win.zone(202.4, 30.0), Zone::Sure);
        assert_eq!(win.zone(202.5, 30.0), Zone::Blocked);
        assert_eq!(win.zone(247.4, 30.0), Zone::Blocked);
        assert_eq!(win.zone(247.5, 30.0), Zone::Sure);
        assert_eq!(win.zone(292.4, 30.0), Zone::Sure);
        assert_eq!(win.zone(292.5, 30.0), Zone::Blocked);
        assert_eq!(win.zone(337.4, 30.0), Zone::Blocked);
        assert_eq!(win.zone(337.5, 30.0), Zone::Sure);
    }

    #[test]
    fn randfaelle_nan_winkel_und_hoehen() {
        // −5° landet in Sektor 35 (355°), 725° in Sektor 0 (5°).
        let mut sights = Vec::new();
        for i in 0..5_u32 {
            sights.push(Sight { azimuth: -5.0, altitude: 30.0 + f64::from(i) * 5.0 });
            sights.push(Sight { azimuth: 725.0, altitude: 40.0 + f64::from(i) * 5.0 });
        }
        let win = SkyWindow::learn(&sights, [DirectionChoice::Learned; DIRECTIONS], true, 15.0);
        assert!(win.sectors()[35].is_some());
        assert!(win.sectors()[0].is_some());

        assert_eq!(win.zone(-5.0, 40.0), win.zone(355.0, 40.0));
        assert_eq!(win.zone(-5.0, 40.0), Zone::Sure);
        assert_eq!(win.zone(725.0, 50.0), win.zone(5.0, 50.0));
        assert_eq!(win.zone(725.0, 50.0), Zone::Sure);

        assert_eq!(win.zone(f64::NAN, 45.0), Zone::Blocked);
        assert_eq!(win.zone(f64::INFINITY, 45.0), Zone::Blocked);
        assert_eq!(win.zone(f64::NEG_INFINITY, 45.0), Zone::Blocked);
        assert_eq!(win.zone(180.0, f64::NAN), Zone::Blocked);
        assert_eq!(win.zone(180.0, f64::INFINITY), Zone::Blocked);
        assert_eq!(win.zone(180.0, 91.0), Zone::Blocked);
        assert_eq!(win.zone(180.0, -1.0), Zone::Blocked);

        let nan_min = SkyWindow::learn(&[], [DirectionChoice::Free; DIRECTIONS], false, f64::NAN);
        assert_eq!(nan_min.zone(0.0, 45.0), Zone::Blocked);
    }
}
