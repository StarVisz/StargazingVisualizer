//! Standorte: nahe beieinander liegende Aufnahmeorte zusammenfassen.

use astro_night::Site;

/// Ein Aufnahmeort aus dem Index und wie oft er vorkommt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sighting {
    pub site: Site,
    pub frames: u32,
    /// Der Nutzer hat diesem Ort etwas gegeben: Er bildet immer selbst einen Standort.
    pub pinned: bool,
}

/// Standort aus einem oder mehreren Aufnahmeorten.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Der festgehaltene Ort oder sonst der Aufnahmeort mit den meisten Aufnahmen, kein Mittelwert.
    pub site: Site,
    /// Stellen in der übergebenen Liste, aufsteigend.
    pub members: Vec<usize>,
    pub frames: u32,
}

const EARTH_RADIUS_KM: f64 = 6_371.0;

/// Großkreis-Abstand in Kilometern (Erdradius 6371 km).
pub fn distance_km(a: Site, b: Site) -> f64 {
    let lat1 = a.latitude.to_radians();
    let lat2 = b.latitude.to_radians();
    let dlat = (b.latitude - a.latitude).to_radians();
    let dlon = (b.longitude - a.longitude).to_radians();

    let sin_dlat = (0.5 * dlat).sin();
    let sin_dlon = (0.5 * dlon).sin();
    let h = sin_dlat * sin_dlat + lat1.cos() * lat2.cos() * sin_dlon * sin_dlon;
    // Gegen Rundungsfehler leicht über 1 bei gegenüberliegenden Punkten begrenzen.
    let c = 2.0 * h.clamp(0.0, 1.0).sqrt().atan2((1.0 - h).clamp(0.0, 1.0).sqrt());
    EARTH_RADIUS_KM * c
}

/// Fasst Orte zusammen: Zuerst bildet jeder festgehaltene Ort (`pinned`) selbst einen Standort (nach Aufnahmen
/// absteigend, wird nie von einem anderen aufgenommen). Nicht festgehaltene Orte gehen zum nächstgelegenen
/// festgehaltenen Standort bis einschließlich `radius_km`. Alle übrigen Orte werden wie bisher zusammengefasst: der
/// häufigste bildet einen Standort und nimmt alles bis `radius_km` um sich auf, dann der nächste. Gleichstand: die
/// kleinere Stelle in der Liste. Ergebnis nach Aufnahmen absteigend, bei Gleichstand nach der kleinsten Stelle in
/// `members`.
pub fn places(sightings: &[Sighting], radius_km: f64) -> Vec<Place> {
    if sightings.is_empty() {
        return Vec::new();
    }

    let mut used = vec![false; sightings.len()];
    let mut result = Vec::new();
    let allow_merge = radius_km >= 0.0;

    let mut pinned_order: Vec<usize> = (0..sightings.len()).filter(|&i| sightings[i].pinned).collect();
    pinned_order.sort_by(|&a, &b| sightings[b].frames.cmp(&sightings[a].frames).then_with(|| a.cmp(&b)));

    for idx in pinned_order {
        used[idx] = true;
        result.push(Place { site: sightings[idx].site, members: vec![idx], frames: sightings[idx].frames });
    }

    if allow_merge && !result.is_empty() {
        for (idx, sighting) in sightings.iter().enumerate() {
            if used[idx] {
                continue;
            }
            let mut best: Option<(usize, f64)> = None;
            for (p_idx, place) in result.iter().enumerate() {
                let d = distance_km(place.site, sighting.site);
                if d <= radius_km && best.is_none_or(|(_, best_d)| d < best_d) {
                    best = Some((p_idx, d));
                }
            }
            if let Some((best_p, _)) = best {
                used[idx] = true;
                result[best_p].members.push(idx);
                result[best_p].frames = result[best_p].frames.saturating_add(sighting.frames);
            }
        }
        for place in &mut result {
            place.members.sort_unstable();
        }
    }

    let mut free_order: Vec<usize> = (0..sightings.len()).filter(|&i| !used[i]).collect();
    free_order.sort_by(|&a, &b| sightings[b].frames.cmp(&sightings[a].frames).then_with(|| a.cmp(&b)));

    for seed_idx in free_order {
        if used[seed_idx] {
            continue;
        }
        used[seed_idx] = true;
        let seed_site = sightings[seed_idx].site;
        let mut members = vec![seed_idx];
        let mut frames = sightings[seed_idx].frames;

        if allow_merge {
            for (idx, sighting) in sightings.iter().enumerate() {
                if !used[idx] && distance_km(seed_site, sighting.site) <= radius_km {
                    used[idx] = true;
                    members.push(idx);
                    frames = frames.saturating_add(sighting.frames);
                }
            }
        }

        members.sort_unstable();
        result.push(Place { site: seed_site, members, frames });
    }

    result.sort_by(|a, b| b.frames.cmp(&a.frames).then_with(|| a.members.first().cmp(&b.members.first())));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(lat: f64, lon: f64) -> Site {
        Site::new(lat, lon).unwrap()
    }

    fn free(site: Site, frames: u32) -> Sighting {
        Sighting { site, frames, pinned: false }
    }

    fn pinned(site: Site, frames: u32) -> Sighting {
        Sighting { site, frames, pinned: true }
    }

    fn assert_partition(places: &[Place], n: usize) {
        let mut seen = Vec::new();
        for p in places {
            assert!(!p.members.is_empty());
            assert!(p.members.windows(2).all(|w| w[0] < w[1]));
            seen.extend_from_slice(&p.members);
        }
        seen.sort_unstable();
        let expected: Vec<usize> = (0..n).collect();
        assert_eq!(seen, expected);
    }

    #[test]
    fn abstand_und_leere_liste() {
        let a = site(50.0, 10.0);
        let b = site(50.01, 10.0);
        assert!(distance_km(a, a).abs() < 1e-12);
        assert!((distance_km(a, b) - 1.112).abs() < 0.002);
        assert!((distance_km(a, b) - distance_km(b, a)).abs() < 1e-12);

        assert!(places(&[], 2.0).is_empty());
    }

    #[test]
    fn kette_wandert_nicht_davon() {
        // 0,0135° Breite entsprechen etwa 1,50 km.
        let a = site(50.0, 10.0);
        let b = site(50.0135, 10.0);
        let c = site(50.0270, 10.0);
        assert!((distance_km(a, b) - 1.5).abs() < 0.02);
        assert!((distance_km(b, c) - 1.5).abs() < 0.02);
        assert!((distance_km(a, c) - 3.0).abs() < 0.03);

        let sightings = [free(a, 100), free(b, 5), free(c, 50)];
        let res = places(&sightings, 2.0);
        assert_partition(&res, sightings.len());
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], Place { site: a, members: vec![0, 1], frames: 105 });
        assert_eq!(res[1], Place { site: c, members: vec![2], frames: 50 });
    }

    #[test]
    fn gleichstand_und_reihenfolge() {
        // Gleichstand innerhalb des Radius: kleinere Stelle gewinnt als Zentrum.
        let p0 = site(50.0, 10.0);
        let p1 = site(50.005, 10.0);
        let merged = places(&[free(p0, 20), free(p1, 20)], 2.0);
        assert_partition(&merged, 2);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0], Place { site: p0, members: vec![0, 1], frames: 40 });

        // Gleichstand bei Gesamtzahl nach Zusammenfassung: kleinste Stelle in members entscheidet.
        let far = site(50.1, 10.0);
        let sightings = [free(p0, 5), free(far, 11), free(p1, 6)];
        let res = places(&sightings, 2.0);
        assert_partition(&res, sightings.len());
        assert_eq!(res.len(), 2);
        // Stelle 2 (6 Aufnahmen) bildet Zentrum und nimmt Stelle 0 (5) auf -> zusammen 11, members [0, 2].
        // Stelle 1 hat ebenfalls 11, members [1]. Kleinste Stelle 0 < 1, also zuerst [0, 2].
        assert_eq!(res[0], Place { site: p1, members: vec![0, 2], frames: 11 });
        assert_eq!(res[1], Place { site: far, members: vec![1], frames: 11 });

        // Ungültiger Radius (negativ / NaN) lässt alle Orte getrennt und verliert keine Stelle.
        let neg = places(&sightings, -1.0);
        assert_partition(&neg, sightings.len());
        assert_eq!(neg.len(), 3);
        let nan = places(&sightings, f64::NAN);
        assert_partition(&nan, sightings.len());
        assert_eq!(nan.len(), 3);
    }

    #[test]
    fn festgehaltene_standorte() {
        // Zwei festgehaltene Orte innerhalb des Radius bleiben eigene Standorte.
        let a = site(50.0, 10.0);
        let b = site(50.005, 10.0); // ~0,56 km
        let two_pinned = [pinned(a, 100), pinned(b, 10)];
        let res = places(&two_pinned, 2.0);
        assert_partition(&res, two_pinned.len());
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], Place { site: a, members: vec![0], frames: 100 });
        assert_eq!(res[1], Place { site: b, members: vec![1], frames: 10 });

        // Festgehaltener Ort neben einem häufigeren freien Ort außerhalb des Radius, mit einem dritten Ort dazwischen:
        // beide bleiben eigene Standorte, und der mittlere geht zum festgehaltenen statt zum häufigeren.
        let freq = site(50.0, 10.0);
        let mid = site(50.0135, 10.0); // ~1,50 km zu freq, ~1,00 km zu pin
        let pin = site(50.0225, 10.0); // ~2,50 km zu freq (> 2 km)
        let beside = [free(freq, 100), free(mid, 20), pinned(pin, 5)];
        let res = places(&beside, 2.0);
        assert_partition(&res, beside.len());
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], Place { site: freq, members: vec![0], frames: 100 });
        assert_eq!(res[1], Place { site: pin, members: vec![1, 2], frames: 25 });

        // Liegt der häufigere freie Ort selbst im Radius des festgehaltenen, geht er zum festgehaltenen Standort
        // (der festgehaltene wird nie vom häufigeren geschluckt).
        let absorbed = [free(a, 100), pinned(b, 5)];
        let res = places(&absorbed, 2.0);
        assert_partition(&res, absorbed.len());
        assert_eq!(res.len(), 1);
        assert_eq!(res[0], Place { site: b, members: vec![0, 1], frames: 105 });

        // Freier Ort zwischen zwei festgehaltenen geht zum näheren, auch wenn der fernere mehr Aufnahmen hat.
        let p_far = site(50.0, 10.0);
        let free_pt = site(50.0135, 10.0); // ~1,50 km zu p_far, ~0,50 km zu p_near
        let p_near = site(50.0180, 10.0);
        let between = [pinned(p_far, 100), free(free_pt, 20), pinned(p_near, 5)];
        let res = places(&between, 2.0);
        assert_partition(&res, between.len());
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], Place { site: p_far, members: vec![0], frames: 100 });
        assert_eq!(res[1], Place { site: p_near, members: vec![1, 2], frames: 25 });

        // Gleichstand beim Abstand zu zwei festgehaltenen: der häufigere festgehaltene gewinnt
        // (exakte binäre Schritte 1/128°, damit beide Abstände bitgleich sind).
        let eq_a = site(50.0, 10.0);
        let eq_mid = site(50.007_812_5, 10.0);
        let eq_b = site(50.015_625, 10.0);
        let tie_b = [pinned(eq_a, 10), free(eq_mid, 5), pinned(eq_b, 50)];
        let res = places(&tie_b, 2.0);
        assert_partition(&res, tie_b.len());
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], Place { site: eq_b, members: vec![1, 2], frames: 55 });
        assert_eq!(res[1], Place { site: eq_a, members: vec![0], frames: 10 });

        let tie_a = [pinned(eq_a, 50), free(eq_mid, 5), pinned(eq_b, 10)];
        let res = places(&tie_a, 2.0);
        assert_partition(&res, tie_a.len());
        assert_eq!(res.len(), 2);
        assert_eq!(res[0], Place { site: eq_a, members: vec![0, 1], frames: 55 });
        assert_eq!(res[1], Place { site: eq_b, members: vec![2], frames: 10 });
    }
}
