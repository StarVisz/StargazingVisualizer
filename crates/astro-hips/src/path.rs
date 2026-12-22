//! Relative Adressen innerhalb eines HiPS, z. B. `Norder5/Dir0/Npix123.jpg`.
//!
//! Nach IVOA HiPS 1.0, Abschnitt 4.1: Kachel `Npix{n}` der Stufe `k` liegt im Ordner `Dir{d}` mit
//! `d = (n / 10000) * 10000` (ganzzahlig). Jede Stufe hat `12 · 4^k` Kacheln.

/// Höchste Stufe, die ein HiPS haben kann (HEALPix mit 64-Bit-Pixelnummern).
pub const MAX_ORDER: u8 = 29;

const DIR_GROUP_SIZE: u64 = 10_000;
const MAX_ALL_TILES_ORDER: u8 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TileFormat {
    Jpeg,
    Png,
}

impl TileFormat {
    /// Dateiendung ohne Punkt: `jpg` oder `png`.
    pub fn extension(self) -> &'static str {
        match self {
            TileFormat::Jpeg => "jpg",
            TileFormat::Png => "png",
        }
    }

    /// `image/jpeg` oder `image/png`.
    pub fn mime(self) -> &'static str {
        match self {
            TileFormat::Jpeg => "image/jpeg",
            TileFormat::Png => "image/png",
        }
    }
}

/// Ein Teil eines HiPS, den die App lädt, speichert und ausliefert. Alles andere (`index.html`, `preview.jpg`,
/// Metadaten von Katalog-HiPS) braucht die App nicht und wird abgelehnt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HipsPath {
    /// `properties`: Beschreibung des HiPS (Text).
    Properties,
    /// `Moc.fits`: Abdeckung am Himmel.
    Moc,
    /// `Norder3/Allsky.jpg`: alle Kacheln einer Stufe verkleinert in einem Bild.
    Allsky { order: u8, format: TileFormat },
    /// `Norder5/Dir0/Npix123.jpg`
    Tile { order: u8, npix: u64, format: TileFormat },
}

impl HipsPath {
    /// Liest einen relativen Pfad, wie er hinter der Kennung der Himmelsquelle in der Adresse steht.
    ///
    /// Erlaubt sind genau diese Formen, sonst `None`:
    /// - `properties`
    /// - `Moc.fits`
    /// - `Norder{k}/Allsky.{jpg|png}`
    /// - `Norder{k}/Dir{d}/Npix{n}.{jpg|png}`
    ///
    /// Bedingungen: `k <= MAX_ORDER`, `n < tile_count(k)`, `d == (n / 10000) * 10000`. Zahlen sind dezimal, ohne
    /// Vorzeichen, ohne führende Nullen (nur `0` selbst), ohne Leerzeichen. Groß- und Kleinschreibung genau wie
    /// oben, Endungen klein. Kein führender oder doppelter Schrägstrich, kein `\`, kein `..`, keine Abfrage (`?`)
    /// und kein Anker (`#`): Der Aufrufer übergibt nur den Pfad. So gibt es für jede Kachel genau eine Schreibweise,
    /// und keine Adresse führt aus dem HiPS hinaus.
    pub fn parse(path: &str) -> Option<HipsPath> {
        if path == "properties" {
            return Some(HipsPath::Properties);
        }
        if path == "Moc.fits" {
            return Some(HipsPath::Moc);
        }

        let mut segments = path.split('/');
        let first = segments.next()?;
        let order_str = first.strip_prefix("Norder")?;
        let order = parse_strict_order(order_str)?;

        let second = segments.next()?;
        match segments.next() {
            None => {
                let ext = second.strip_prefix("Allsky.")?;
                let format = parse_format(ext)?;
                Some(HipsPath::Allsky { order, format })
            }
            Some(third) => {
                if segments.next().is_some() {
                    return None;
                }
                let dir_str = second.strip_prefix("Dir")?;
                let dir = parse_strict_u64(dir_str)?;

                let rest = third.strip_prefix("Npix")?;
                let (npix_str, ext) = rest.split_once('.')?;
                let format = parse_format(ext)?;
                let npix = parse_strict_u64(npix_str)?;

                if npix >= tile_count(order) {
                    return None;
                }
                if dir != (npix / DIR_GROUP_SIZE) * DIR_GROUP_SIZE {
                    return None;
                }
                Some(HipsPath::Tile { order, npix, format })
            }
        }
    }

    /// Relativer Pfad, Gegenstück zu [`HipsPath::parse`]: `parse(&p.to_path()) == Some(p)` für jedes gültige `p`.
    pub fn to_path(&self) -> String {
        match *self {
            HipsPath::Properties => "properties".to_owned(),
            HipsPath::Moc => "Moc.fits".to_owned(),
            HipsPath::Allsky { order, format } => {
                let ext = format.extension();
                format!("Norder{order}/Allsky.{ext}")
            }
            HipsPath::Tile { order, npix, format } => {
                let dir = (npix / DIR_GROUP_SIZE) * DIR_GROUP_SIZE;
                let ext = format.extension();
                format!("Norder{order}/Dir{dir}/Npix{npix}.{ext}")
            }
        }
    }

    /// `text/plain; charset=utf-8` für `properties`, `application/fits` für `Moc.fits`, sonst der MIME-Typ des
    /// Bildformats.
    pub fn mime(&self) -> &'static str {
        match *self {
            HipsPath::Properties => "text/plain; charset=utf-8",
            HipsPath::Moc => "application/fits",
            HipsPath::Allsky { format, .. } | HipsPath::Tile { format, .. } => format.mime(),
        }
    }
}

/// Zahl der Kacheln einer Stufe: `12 · 4^order`. Für `order > MAX_ORDER` die Zahl von `MAX_ORDER`.
pub fn tile_count(order: u8) -> u64 {
    let clamped = order.min(MAX_ORDER);
    12u64 << (2 * u32::from(clamped))
}

/// Alle Kacheln der Stufen 0 bis `max_order` (einschließlich), sortiert nach Stufe, dann nach `npix`.
/// Gedacht für das vollständige Laden kleiner HiPS (bis Stufe 4 sind es 4.092 Kacheln).
/// `max_order` über 6 wird auf 6 begrenzt (65.532 Kacheln), damit niemand versehentlich Millionen anlegt.
pub fn all_tiles(max_order: u8, format: TileFormat) -> Vec<HipsPath> {
    let limit = max_order.min(MAX_ALL_TILES_ORDER);
    let total: usize = (0..=limit)
        .map(|order| usize::try_from(tile_count(order)).unwrap_or(0))
        .sum();
    let mut tiles = Vec::with_capacity(total);
    for order in 0..=limit {
        for npix in 0..tile_count(order) {
            tiles.push(HipsPath::Tile { order, npix, format });
        }
    }
    tiles
}

fn parse_strict_u64(text: &str) -> Option<u64> {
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
    text.parse::<u64>().ok()
}

fn parse_strict_order(text: &str) -> Option<u8> {
    let value = parse_strict_u64(text)?;
    let order = u8::try_from(value).ok()?;
    (order <= MAX_ORDER).then_some(order)
}

fn parse_format(ext: &str) -> Option<TileFormat> {
    match ext {
        "jpg" => Some(TileFormat::Jpeg),
        "png" => Some(TileFormat::Png),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_paths() {
        assert_eq!(HipsPath::parse("properties"), Some(HipsPath::Properties));
        assert_eq!(
            HipsPath::parse("Norder3/Allsky.jpg"),
            Some(HipsPath::Allsky { order: 3, format: TileFormat::Jpeg })
        );
        assert_eq!(
            HipsPath::parse("Norder3/Allsky.png"),
            Some(HipsPath::Allsky { order: 3, format: TileFormat::Png })
        );
        assert_eq!(
            HipsPath::parse("Norder0/Dir0/Npix0.jpg"),
            Some(HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg })
        );
        assert_eq!(
            HipsPath::parse("Norder0/Dir0/Npix11.png"),
            Some(HipsPath::Tile { order: 0, npix: 11, format: TileFormat::Png })
        );
        assert_eq!(
            HipsPath::parse("Norder4/Dir0/Npix3071.jpg"),
            Some(HipsPath::Tile { order: 4, npix: 3_071, format: TileFormat::Jpeg })
        );
        assert_eq!(
            HipsPath::parse("Norder9/Dir40000/Npix40001.jpg"),
            Some(HipsPath::Tile { order: 9, npix: 40_001, format: TileFormat::Jpeg })
        );
        assert_eq!(
            HipsPath::parse("Norder29/Dir3458764513820540000/Npix3458764513820540927.jpg"),
            Some(HipsPath::Tile {
                order: 29,
                npix: 3_458_764_513_820_540_927,
                format: TileFormat::Jpeg,
            })
        );
    }

    #[test]
    fn rejects_invalid_paths() {
        let invalid = [
            // Zu große Kachelnummer
            "Norder0/Dir0/Npix12.jpg",
            "Norder4/Dir0/Npix3072.jpg",
            "Norder29/Dir3458764513820540000/Npix3458764513820540928.jpg",
            // Falscher Ordner
            "Norder9/Dir0/Npix40001.jpg",
            "Norder9/Dir40001/Npix40001.jpg",
            // Stufe über MAX_ORDER
            "Norder30/Dir0/Npix0.jpg",
            "Norder30/Allsky.jpg",
            // Führende Nullen
            "Norder03/Dir0/Npix0.jpg",
            "Norder3/Dir00/Npix0.jpg",
            "Norder3/Dir0/Npix007.jpg",
            // Vorzeichen und Leerzeichen
            "Norder3/Dir0/Npix-1.jpg",
            "Norder3/Dir0/Npix+1.jpg",
            "Norder 3/Dir0/Npix1.jpg",
            // Falsche oder fehlende Dateiendung
            "Norder3/Dir0/Npix1.JPG",
            "Norder3/Dir0/Npix1.jpeg",
            "Norder3/Dir0/Npix1.fits",
            "Norder3/Dir0/Npix1",
            // Abweichungen von properties
            "/properties",
            "properties/",
            "Properties",
            "properties?v=1",
            "properties#x",
            " properties",
            // Doppelte/falsche Trenner und Pfadausbruch
            "Norder3//Dir0/Npix1.jpg",
            r"Norder3\Dir0\Npix1.jpg",
            "../properties",
            "Norder3/Dir0/../Dir0/Npix1.jpg",
            // Andere HiPS-Dateien und leere Eingabe
            "moc.fits",
            "Moc.fits/",
            "index.html",
            "preview.jpg",
            "Norder3/Allsky.tsv",
            "",
            // Zahlen mit 30 Ziffern (kein Überlauf, keine Panik)
            "Norder123456789012345678901234567890/Allsky.jpg",
            "Norder3/Dir123456789012345678901234567890/Npix0.jpg",
            "Norder3/Dir0/Npix123456789012345678901234567890.jpg",
            "Norder3/Dir123456789012345678901234567890/Npix123456789012345678901234567890.jpg",
            // Abfrage, Anker oder nachgestellter Schrägstrich an Kacheln
            "Norder3/Allsky.jpg?v=1",
            "Norder3/Dir0/Npix1.jpg#top",
            "Norder3/Dir0/Npix1.jpg/",
            "Norder3/Allsky.jpg/",
        ];
        for path in invalid {
            assert_eq!(HipsPath::parse(path), None, "erwartet None für {path:?}");
        }
    }

    #[test]
    fn roundtrips_to_path_and_mime() {
        let samples = [
            (HipsPath::Properties, "properties", "text/plain; charset=utf-8"),
            (HipsPath::Moc, "Moc.fits", "application/fits"),
            (
                HipsPath::Allsky { order: 0, format: TileFormat::Jpeg },
                "Norder0/Allsky.jpg",
                "image/jpeg",
            ),
            (
                HipsPath::Allsky { order: 3, format: TileFormat::Png },
                "Norder3/Allsky.png",
                "image/png",
            ),
            (
                HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg },
                "Norder0/Dir0/Npix0.jpg",
                "image/jpeg",
            ),
            (
                HipsPath::Tile { order: 0, npix: 11, format: TileFormat::Png },
                "Norder0/Dir0/Npix11.png",
                "image/png",
            ),
            (
                HipsPath::Tile { order: 4, npix: 3_071, format: TileFormat::Jpeg },
                "Norder4/Dir0/Npix3071.jpg",
                "image/jpeg",
            ),
            (
                HipsPath::Tile { order: 9, npix: 40_001, format: TileFormat::Jpeg },
                "Norder9/Dir40000/Npix40001.jpg",
                "image/jpeg",
            ),
            (
                HipsPath::Tile {
                    order: 29,
                    npix: 3_458_764_513_820_540_927,
                    format: TileFormat::Png,
                },
                "Norder29/Dir3458764513820540000/Npix3458764513820540927.png",
                "image/png",
            ),
        ];

        for (hips_path, expected_str, expected_mime) in samples {
            let rendered = hips_path.to_path();
            assert_eq!(rendered, expected_str);
            assert_eq!(HipsPath::parse(&rendered), Some(hips_path));
            assert_eq!(hips_path.mime(), expected_mime);
        }

        assert_eq!(TileFormat::Jpeg.extension(), "jpg");
        assert_eq!(TileFormat::Png.extension(), "png");
        assert_eq!(TileFormat::Jpeg.mime(), "image/jpeg");
        assert_eq!(TileFormat::Png.mime(), "image/png");
    }

    #[test]
    fn tile_counts_match_healpix_formula() {
        assert_eq!(tile_count(0), 12);
        assert_eq!(tile_count(1), 48);
        assert_eq!(tile_count(4), 3_072);
        assert_eq!(tile_count(9), 3_145_728);
        assert_eq!(tile_count(29), 3_458_764_513_820_540_928);
        assert_eq!(tile_count(30), 3_458_764_513_820_540_928);
        assert_eq!(tile_count(u8::MAX), 3_458_764_513_820_540_928);
    }

    #[test]
    fn all_tiles_order_and_clamping() {
        let tiles = all_tiles(4, TileFormat::Jpeg);
        assert_eq!(tiles.len(), 4_092);
        assert_eq!(
            tiles.first(),
            Some(&HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Jpeg })
        );
        assert_eq!(
            tiles.last(),
            Some(&HipsPath::Tile { order: 4, npix: 3_071, format: TileFormat::Jpeg })
        );
        for pair in tiles.windows(2) {
            let (
                HipsPath::Tile { order: o1, npix: n1, .. },
                HipsPath::Tile { order: o2, npix: n2, .. },
            ) = (pair[0], pair[1])
            else {
                panic!("all_tiles darf nur Tile-Einträge liefern");
            };
            assert!((o1, n1) < (o2, n2));
        }

        let clamped = all_tiles(9, TileFormat::Png);
        assert_eq!(clamped.len(), 65_532);
        assert_eq!(
            clamped.first(),
            Some(&HipsPath::Tile { order: 0, npix: 0, format: TileFormat::Png })
        );
        assert_eq!(
            clamped.last(),
            Some(&HipsPath::Tile { order: 6, npix: 49_151, format: TileFormat::Png })
        );
    }
}
