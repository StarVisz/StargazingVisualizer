//! Kachelkoordinaten (`z/x/y`), Pfadprüfung und Hilbert-Kachelnummer nach PMTiles v3.

/// Höchste erlaubte Zoomstufe für Kachelpfade (`{z}/{x}/{y}.mvt`).
const MAX_PATH_ZOOM: u8 = 20;

/// Höchste Zoomstufe, deren gesamte Hilbert-Nummerierung noch in `u64` passt (`(2^64 - 4) / 3`).
const MAX_TILE_ID_ZOOM: u8 = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

/// Liest `{z}/{x}/{y}.mvt`. Alles andere, führende Nullen, Vorzeichen, z über 20, x oder y außerhalb der Zoomstufe: `None`.
pub fn parse_tile_path(path: &str) -> Option<TileKey> {
    let mut segments = path.split('/');
    let z_str = segments.next()?;
    let x_str = segments.next()?;
    let y_file = segments.next()?;
    if segments.next().is_some() {
        return None;
    }

    let y_str = y_file.strip_suffix(".mvt")?;
    let z_val = parse_strict_u32(z_str)?;
    let z = u8::try_from(z_val).ok()?;
    if z > MAX_PATH_ZOOM {
        return None;
    }

    let x = parse_strict_u32(x_str)?;
    let y = parse_strict_u32(y_str)?;
    let side = 1u32 << u32::from(z);
    if x >= side || y >= side {
        return None;
    }

    Some(TileKey { z, x, y })
}

/// Laufende Nummer einer Kachel auf der Hilbert-Kurve nach PMTiles v3.
pub fn tile_id(key: TileKey) -> Option<u64> {
    if key.z > MAX_TILE_ID_ZOOM {
        return None;
    }

    let side = 1u64 << u32::from(key.z);
    let mut tx = u64::from(key.x);
    let mut ty = u64::from(key.y);
    if tx >= side || ty >= side {
        return None;
    }

    // Summe aller Kacheln in Zoomstufen 0..z: (4^z - 1) / 3.
    let base = ((1u64 << (2 * u32::from(key.z))) - 1) / 3;
    let mut dist = 0u64;
    let mut step = side >> 1;
    while step > 0 {
        let rx = u64::from((tx & step) != 0);
        let ry = u64::from((ty & step) != 0);
        dist += ((3 * rx) ^ ry) * step * step;
        if ry == 0 {
            if rx == 1 {
                tx = side - 1 - tx;
                ty = side - 1 - ty;
            }
            std::mem::swap(&mut tx, &mut ty);
        }
        step >>= 1;
    }

    Some(base + dist)
}

fn parse_strict_u32(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return None;
    }
    if !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    text.parse::<u32>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_id_matches_spec_examples() {
        let cases = [
            (TileKey { z: 0, x: 0, y: 0 }, 0u64),
            (TileKey { z: 1, x: 0, y: 0 }, 1),
            (TileKey { z: 1, x: 0, y: 1 }, 2),
            (TileKey { z: 1, x: 1, y: 1 }, 3),
            (TileKey { z: 1, x: 1, y: 0 }, 4),
            (TileKey { z: 2, x: 0, y: 0 }, 5),
            (TileKey { z: 12, x: 3_423, y: 1_763 }, 19_078_479),
        ];
        for (key, expected) in cases {
            assert_eq!(tile_id(key), Some(expected), "falsche Tile-ID für {key:?}");
        }
    }

    #[test]
    fn tile_id_covers_z0_to_z5_without_gaps() {
        let mut ids = Vec::with_capacity(1_365);
        for z in 0u8..=5 {
            let side = 1u32 << u32::from(z);
            for x in 0..side {
                for y in 0..side {
                    let id = tile_id(TileKey { z, x, y }).expect("gültige Kachel");
                    ids.push(id);
                }
            }
        }
        ids.sort_unstable();
        let expected: Vec<u64> = (0..=1_364).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn tile_id_rejects_invalid_keys_and_handles_max_zoom() {
        assert_eq!(tile_id(TileKey { z: 0, x: 1, y: 0 }), None);
        assert_eq!(tile_id(TileKey { z: 0, x: 0, y: 1 }), None);
        assert_eq!(tile_id(TileKey { z: 3, x: 8, y: 0 }), None);
        assert_eq!(tile_id(TileKey { z: 3, x: 0, y: 8 }), None);
        assert_eq!(tile_id(TileKey { z: 32, x: 0, y: 0 }), None);
        assert_eq!(tile_id(TileKey { z: u8::MAX, x: 0, y: 0 }), None);

        let max_coord = (1u32 << 31) - 1;
        assert!(tile_id(TileKey { z: 31, x: 0, y: 0 }).is_some());
        assert!(tile_id(TileKey { z: 31, x: max_coord, y: max_coord }).is_some());
        assert_eq!(tile_id(TileKey { z: 31, x: 1u32 << 31, y: 0 }), None);
    }

    #[test]
    fn parse_tile_path_accepts_valid_paths() {
        assert_eq!(parse_tile_path("0/0/0.mvt"), Some(TileKey { z: 0, x: 0, y: 0 }));
        assert_eq!(parse_tile_path("1/1/0.mvt"), Some(TileKey { z: 1, x: 1, y: 0 }));
        assert_eq!(parse_tile_path("12/3423/1763.mvt"), Some(TileKey { z: 12, x: 3_423, y: 1_763 }));
        assert_eq!(
            parse_tile_path("20/1048575/1048575.mvt"),
            Some(TileKey { z: 20, x: 1_048_575, y: 1_048_575 })
        );
    }

    #[test]
    fn parse_tile_path_rejects_invalid_paths() {
        let invalid = [
            "",
            "0/0/0",
            "0/0/0.pbf",
            "0/0/0.MVT",
            "0/0/0.mvt.gz",
            "/0/0/0.mvt",
            "0/0/0.mvt/",
            "0/0/0.mvt?v=1",
            "0/0/0.mvt#top",
            "0/1/0.mvt",
            "0/0/1.mvt",
            "20/1048576/0.mvt",
            "20/0/1048576.mvt",
            "21/0/0.mvt",
            "00/0/0.mvt",
            "01/0/0.mvt",
            "1/00/0.mvt",
            "1/0/01.mvt",
            "+1/0/0.mvt",
            "-1/0/0.mvt",
            "1/+0/0.mvt",
            "1/0/-0.mvt",
            " 1/0/0.mvt",
            "1/ 0/0.mvt",
            "1/0/0 .mvt",
            "1//0/0.mvt",
            "1/0/.mvt",
            r"1\0\0.mvt",
            "../1/0/0.mvt",
            "1/0/0/0.mvt",
            "999999999999999999999/0/0.mvt",
            "10/999999999999999999999/0.mvt",
        ];
        for path in invalid {
            assert_eq!(parse_tile_path(path), None, "erwartet None für {path:?}");
        }
    }
}
