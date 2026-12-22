//! Umrechnung zwischen Bildpixeln und Himmelskoordinaten (TAN und TAN-SIP).
//!
//! Zwei Pixelsysteme kommen vor:
//! - **FITS-Pixel**: Mitte des ersten gespeicherten Pixels ist (1, 1), Zeilen in Dateireihenfolge.
//! - **Bildpunkte**: (0, 0) ist die obere linke Ecke des Bildes, wie es am Bildschirm steht.

use astro_fits::{Header, Layout, RowOrder};
use serde::{Deserialize, Serialize};

const DEG: f64 = std::f64::consts::PI / 180.0;

/// Koeffizient `(p, q, wert)` für `u^p * v^q`.
type Term = (u8, u8, f64);

/// Verzeichnungskorrektur nach der SIP-Konvention (nur die Vorwärtsrichtung, die Umkehrung wird iteriert).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sip {
    pub a: Vec<Term>,
    pub b: Vec<Term>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wcs {
    pub width: u32,
    pub height: u32,
    /// Referenzpunkt am Himmel (RA, Dec) in Grad, ICRS/J2000.
    pub crval: [f64; 2],
    /// Referenzpunkt in FITS-Pixeln.
    pub crpix: [f64; 2],
    /// Grad je Pixel, `[[xi/x, xi/y], [eta/x, eta/y]]`. `LONPOLE` ist schon eingerechnet.
    pub cd: [[f64; 2]; 2],
    pub sip: Option<Sip>,
    /// `true`, wenn die erste gespeicherte Zeile oben liegt (`ROWORDER = 'TOP-DOWN'`).
    pub top_down: bool,
}

impl Wcs {
    /// `None`, wenn der Kopf keine brauchbare Lösung in TAN-Projektion enthält.
    pub fn from_header(header: &Header, layout: &Layout) -> Option<Wcs> {
        if header.logical("PLTSOLVD") == Some(false) {
            return None;
        }
        let (type1, type2) = (header.text("CTYPE1")?, header.text("CTYPE2")?);
        // Üblich ist RA auf Achse 1. Die vertauschte Reihenfolge ist erlaubt. SIP-Angaben gelten nur mit Endung.
        let (swapped, has_sip) = match (type1, type2) {
            ("RA---TAN", "DEC--TAN") => (false, false),
            ("RA---TAN-SIP", "DEC--TAN-SIP") => (false, true),
            ("DEC--TAN", "RA---TAN") => (true, false),
            ("DEC--TAN-SIP", "RA---TAN-SIP") => (true, true),
            _ => return None,
        };
        let mut crval = [header.float("CRVAL1")?, header.float("CRVAL2")?];
        let crpix = [header.float("CRPIX1")?, header.float("CRPIX2")?];
        let mut cd = linear_matrix(header, swapped)?;
        if swapped {
            crval.swap(0, 1);
            cd.swap(0, 1);
        }

        // LONPOLE ungleich 180° dreht die Projektionsebene. Am Himmelsnordpol ist 0° der Standard.
        let default_pole = if crval[1] >= 90.0 { 0.0 } else { 180.0 };
        let turn = (180.0 - header.float("LONPOLE").unwrap_or(default_pole)) * DEG;
        if turn.abs() > 1e-12 {
            let (s, c) = turn.sin_cos();
            cd = [
                [c * cd[0][0] - s * cd[1][0], c * cd[0][1] - s * cd[1][1]],
                [s * cd[0][0] + c * cd[1][0], s * cd[0][1] + c * cd[1][1]],
            ];
        }

        let wcs = Wcs {
            width: layout.width,
            height: layout.height,
            crval,
            crpix,
            cd,
            sip: has_sip.then(|| read_sip(header)).flatten(),
            top_down: layout.row_order == RowOrder::TopDown,
        };
        let sane = wcs.determinant().is_finite()
            && wcs.determinant().abs() > 1e-18
            && crval[1].abs() <= 90.0
            && cd.iter().flatten().chain(&crval).chain(&crpix).all(|v| v.is_finite());
        sane.then_some(wcs)
    }

    fn determinant(&self) -> f64 {
        self.cd[0][0] * self.cd[1][1] - self.cd[0][1] * self.cd[1][0]
    }

    /// FITS-Pixel in die Tangentialebene (Grad).
    fn pixel_to_plane(&self, x: f64, y: f64) -> (f64, f64) {
        let (mut u, mut v) = (x - self.crpix[0], y - self.crpix[1]);
        if let Some(sip) = &self.sip {
            (u, v) = (u + polynomial(&sip.a, u, v).value, v + polynomial(&sip.b, u, v).value);
        }
        (self.cd[0][0] * u + self.cd[0][1] * v, self.cd[1][0] * u + self.cd[1][1] * v)
    }

    /// FITS-Pixel nach (RA, Dec) in Grad, RA in 0..360.
    pub fn pixel_to_sky(&self, x: f64, y: f64) -> (f64, f64) {
        let (xi, eta) = self.pixel_to_plane(x, y);
        tangent_to_sky(xi * DEG, eta * DEG, self.crval)
    }

    /// (RA, Dec) in Grad nach FITS-Pixel. `None` auf der abgewandten Himmelsseite oder bei ungültigen Koordinaten.
    /// Der Punkt kann außerhalb des Bildes liegen.
    pub fn sky_to_pixel(&self, ra: f64, dec: f64) -> Option<(f64, f64)> {
        let (xi, eta) = sky_to_tangent(ra, dec, self.crval)?;
        let (xi, eta) = (xi / DEG, eta / DEG);
        let det = self.determinant();
        if !det.is_normal() {
            return None;
        }
        let linear = (
            (self.cd[1][1] * xi - self.cd[0][1] * eta) / det,
            (self.cd[0][0] * eta - self.cd[1][0] * xi) / det,
        );
        let (u, v) = self.sip.as_ref().and_then(|sip| self.undo_sip(sip, linear)).unwrap_or(linear);
        let (x, y) = (u + self.crpix[0], v + self.crpix[1]);
        (x.is_finite() && y.is_finite()).then_some((x, y))
    }

    /// Kehrt die Verzeichnung mit dem Newton-Verfahren um. `None` weit außerhalb des Bildes und ohne Lösung:
    /// Dort läuft das Polynom davon, und die lineare Näherung ist die bessere Antwort.
    fn undo_sip(&self, sip: &Sip, target: (f64, f64)) -> Option<(f64, f64)> {
        // Gemessen ab der Bildmitte, nicht ab CRPIX: Bei Ausschnitten kann der Referenzpunkt weit weg liegen.
        let middle = (
            (f64::from(self.width) + 1.0) / 2.0 - self.crpix[0],
            (f64::from(self.height) + 1.0) / 2.0 - self.crpix[1],
        );
        let limit = 1.5 * f64::from(self.width.max(self.height));
        if !target.0.is_finite()
            || !target.1.is_finite()
            || !middle.0.is_finite()
            || !middle.1.is_finite()
            || (target.0 - middle.0).abs() > limit
            || (target.1 - middle.1).abs() > limit
        {
            return None;
        }
        let (mut u, mut v) = target;
        for _ in 0..30 {
            let (a, b) = (polynomial(&sip.a, u, v), polynomial(&sip.b, u, v));
            let (du, dv) = (u + a.value - target.0, v + b.value - target.1);
            let det = (1.0 + a.by_u) * (1.0 + b.by_v) - a.by_v * b.by_u;
            // Dreht sich das Vorzeichen um, faltet sich das Polynom: Das ist nicht mehr das Bild.
            if !det.is_normal() || det <= 0.0 {
                return None;
            }
            let step = (((1.0 + b.by_v) * du - a.by_v * dv) / det, ((1.0 + a.by_u) * dv - b.by_u * du) / det);
            (u, v) = (u - step.0, v - step.1);
            if !u.is_finite() || !v.is_finite() {
                return None;
            }
            if step.0.abs() + step.1.abs() < 1e-9 {
                return Some((u, v));
            }
        }
        None
    }

    /// Bildpunkt (0, 0 = obere linke Ecke) nach (RA, Dec).
    pub fn image_to_sky(&self, column: f64, row: f64) -> (f64, f64) {
        self.pixel_to_sky(column + 0.5, self.flip(row))
    }

    /// (RA, Dec) nach Bildpunkt (0, 0 = obere linke Ecke).
    pub fn sky_to_image(&self, ra: f64, dec: f64) -> Option<(f64, f64)> {
        let (x, y) = self.sky_to_pixel(ra, dec)?;
        let row = if self.top_down { y - 0.5 } else { f64::from(self.height) + 0.5 - y };
        Some((x - 0.5, row))
    }

    fn flip(&self, row: f64) -> f64 {
        if self.top_down { row + 0.5 } else { f64::from(self.height) + 0.5 - row }
    }

    pub fn center(&self) -> (f64, f64) {
        self.image_to_sky(f64::from(self.width) / 2.0, f64::from(self.height) / 2.0)
    }

    /// Bogensekunden je Pixel (geometrisches Mittel beider Achsen).
    pub fn scale_arcsec(&self) -> f64 {
        self.determinant().abs().sqrt() * 3600.0
    }

    /// Breite und Höhe des Bildfelds in Grad.
    pub fn field_deg(&self) -> (f64, f64) {
        (
            f64::from(self.width) * self.cd[0][0].hypot(self.cd[1][0]),
            f64::from(self.height) * self.cd[0][1].hypot(self.cd[1][1]),
        )
    }

    /// Winkel zwischen Bildoberkante und Himmelsnorden in Grad (-180..180), positiv gegen den Uhrzeigersinn
    /// am Bildschirm. 0 heißt: Norden ist oben.
    pub fn north_angle_deg(&self) -> f64 {
        let (cx, cy) = (f64::from(self.width) / 2.0, f64::from(self.height) / 2.0);
        let (ra, dec) = self.center();
        let step = if dec < 89.0 { 0.01 } else { -0.01 };
        match self.sky_to_image(ra, dec + step) {
            Some((x, y)) => {
                let (dx, dy) = ((x - cx) * step.signum(), (y - cy) * step.signum());
                (-dx).atan2(-dy) / DEG
            }
            None => 0.0,
        }
    }

    /// `true`, wenn Ost und West gegenüber dem Anblick am Himmel vertauscht sind.
    pub fn mirrored(&self) -> bool {
        (self.determinant() > 0.0) != self.top_down
    }

    /// Umriss am Himmel als geschlossener Linienzug im Bildschirmsinn ab der oberen linken Ecke,
    /// `per_side` Punkte je Kante (mindestens 1).
    pub fn footprint(&self, per_side: u32) -> Vec<(f64, f64)> {
        let n = per_side.max(1);
        let (w, h) = (f64::from(self.width), f64::from(self.height));
        let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h), (0.0, 0.0)];
        corners
            .windows(2)
            .flat_map(|edge| {
                (0..n).map(move |i| {
                    let t = f64::from(i) / f64::from(n);
                    (edge[0].0 + (edge[1].0 - edge[0].0) * t, edge[0].1 + (edge[1].1 - edge[0].1) * t)
                })
            })
            .map(|(x, y)| self.image_to_sky(x, y))
            .collect()
    }

    /// Liegt die Himmelsposition im Bild?
    pub fn contains(&self, ra: f64, dec: f64) -> bool {
        self.sky_to_image(ra, dec).is_some_and(|(x, y)| {
            x >= 0.0 && y >= 0.0 && x <= f64::from(self.width) && y <= f64::from(self.height)
        })
    }

    /// Lösung für dasselbe Bild in anderer Größe (z. B. eine Vorschau).
    pub fn resized(&self, width: u32, height: u32) -> Wcs {
        let sx = f64::from(width.max(1)) / f64::from(self.width.max(1));
        let sy = f64::from(height.max(1)) / f64::from(self.height.max(1));
        let scale_terms = |terms: &[Term], own: f64| {
            terms
                .iter()
                .map(|&(p, q, c)| (p, q, c * own / (sx.powi(i32::from(p)) * sy.powi(i32::from(q)))))
                .collect()
        };
        Wcs {
            width,
            height,
            crval: self.crval,
            crpix: [(self.crpix[0] - 0.5) * sx + 0.5, (self.crpix[1] - 0.5) * sy + 0.5],
            cd: [[self.cd[0][0] / sx, self.cd[0][1] / sy], [self.cd[1][0] / sx, self.cd[1][1] / sy]],
            sip: self.sip.as_ref().map(|sip| Sip { a: scale_terms(&sip.a, sx), b: scale_terms(&sip.b, sy) }),
            top_down: self.top_down,
        }
    }

    /// Dieselbe Lösung mit Zeilenzählung von unten (`top_down = false`). Ohne `top_down`
    /// unverändert.
    pub fn bottom_up(&self) -> Wcs {
        if !self.top_down {
            return self.clone();
        }
        // Zeile y von oben ist Zeile height + 1 - y von unten, damit kehrt v das Vorzeichen um.
        let flip = |terms: &[Term], negate: bool| -> Vec<Term> {
            terms
                .iter()
                .map(|&(p, q, c)| {
                    let odd = if q % 2 == 1 { -c } else { c };
                    (p, q, if negate { -odd } else { odd })
                })
                .collect()
        };
        Wcs {
            crpix: [self.crpix[0], f64::from(self.height) + 1.0 - self.crpix[1]],
            cd: [[self.cd[0][0], -self.cd[0][1]], [self.cd[1][0], -self.cd[1][1]]],
            sip: self.sip.as_ref().map(|sip| Sip { a: flip(&sip.a, false), b: flip(&sip.b, true) }),
            top_down: false,
            ..self.clone()
        }
    }

    /// Beste verzeichnungsfreie Näherung (Ausgleichsrechnung über ein 17x17-Raster).
    ///
    /// Für Programme, die SIP-Angaben nicht oder falsch rechnen (Aladin Lite 3.9.5 liegt um Bogenminuten daneben). Bei
    /// den vorhandenen Bildern weicht sie höchstens um wenige Pixel ab.
    pub fn without_sip(&self) -> Wcs {
        if self.sip.is_none() {
            return self.clone();
        }
        const N: u32 = 16;
        // Normalgleichungen für xi = a0 + a1*u + a2*v (und ebenso eta), u und v auf -1..1 gebracht.
        let half = (f64::from(self.width.max(1)) / 2.0, f64::from(self.height.max(1)) / 2.0);
        let mut m = [[0.0f64; 3]; 3];
        let mut rhs = [[0.0f64; 3]; 2];
        for i in 0..=N {
            for j in 0..=N {
                let (u, v) =
                    (f64::from(i) / f64::from(N) * 2.0 - 1.0, f64::from(j) / f64::from(N) * 2.0 - 1.0);
                let (x, y) = (u * half.0 + half.0 + 0.5, v * half.1 + half.1 + 0.5);
                let plane = self.pixel_to_plane(x, y);
                if !plane.0.is_finite() || !plane.1.is_finite() {
                    return Wcs { sip: None, ..self.clone() };
                }
                let basis = [1.0, u, v];
                for (row, &br) in basis.iter().enumerate() {
                    for (col, &bc) in basis.iter().enumerate() {
                        m[row][col] += br * bc;
                    }
                    rhs[0][row] += br * plane.0;
                    rhs[1][row] += br * plane.1;
                }
            }
        }
        let (Some(xi), Some(eta)) = (solve3(m, rhs[0]), solve3(m, rhs[1])) else {
            return Wcs { sip: None, ..self.clone() };
        };
        let cd = [[xi[1] / half.0, xi[2] / half.1], [eta[1] / half.0, eta[2] / half.1]];
        let det = cd[0][0] * cd[1][1] - cd[0][1] * cd[1][0];
        if !det.is_normal() {
            return Wcs { sip: None, ..self.clone() };
        }
        // Pixel, an dem die Ebene durch den Referenzpunkt (0, 0) geht.
        let du = (-xi[0] * cd[1][1] + eta[0] * cd[0][1]) / det;
        let dv = (-eta[0] * cd[0][0] + xi[0] * cd[1][0]) / det;
        let crpix = [du + half.0 + 0.5, dv + half.1 + 0.5];
        if !cd.iter().flatten().chain(&crpix).all(|v| v.is_finite()) {
            return Wcs { sip: None, ..self.clone() };
        }
        Wcs { crpix, cd, sip: None, ..self.clone() }
    }
}

/// Winkelabstand zweier Himmelspositionen in Grad. `NaN` bei nicht endlichen Koordinaten oder `|Dec| > 90°`.
pub fn separation_deg(a: (f64, f64), b: (f64, f64)) -> f64 {
    if !a.0.is_finite()
        || !b.0.is_finite()
        || !(-90.0..=90.0).contains(&a.1)
        || !(-90.0..=90.0).contains(&b.1)
    {
        return f64::NAN;
    }
    let (d1, d2) = (a.1 * DEG, b.1 * DEG);
    let (sin_dd, sin_dr) = (((d2 - d1) / 2.0).sin(), ((b.0 - a.0) * DEG / 2.0).sin());
    let h = sin_dd * sin_dd + d1.cos() * d2.cos() * sin_dr * sin_dr;
    2.0 * h.sqrt().clamp(0.0, 1.0).asin() / DEG
}

/// Grad je Pixel in der Reihenfolge der FITS-Achsen.
fn linear_matrix(header: &Header, swapped: bool) -> Option<[[f64; 2]; 2]> {
    let f = |key: &str| header.float(key);
    if ["CD1_1", "CD1_2", "CD2_1", "CD2_2"].iter().any(|key| f(key).is_some()) {
        let cd = |key: &str| f(key).unwrap_or(0.0);
        return Some([[cd("CD1_1"), cd("CD1_2")], [cd("CD2_1"), cd("CD2_2")]]);
    }
    let (d1, d2) = (f("CDELT1")?, f("CDELT2")?);
    if ["PC1_1", "PC1_2", "PC2_1", "PC2_2"].iter().any(|key| f(key).is_some()) {
        let pc = |key: &str, default: f64| f(key).unwrap_or(default);
        return Some([
            [d1 * pc("PC1_1", 1.0), d1 * pc("PC1_2", 0.0)],
            [d2 * pc("PC2_1", 0.0), d2 * pc("PC2_2", 1.0)],
        ]);
    }
    // Ältere Schreibweise: CROTA gehört zur Breitenachse (Dec) und dreht von ihr aus gesehen.
    let (key, sign) = if swapped { ("CROTA1", -1.0) } else { ("CROTA2", 1.0) };
    let (s, c) = (sign * f(key).unwrap_or(0.0) * DEG).sin_cos();
    Some([[d1 * c, -d2 * s], [d1 * s, d2 * c]])
}

fn read_sip(header: &Header) -> Option<Sip> {
    let terms = |axis: &str| -> Vec<Term> {
        let order = header.integer(&format!("{axis}_ORDER")).unwrap_or(0).clamp(0, 9) as u8;
        (0..=order)
            .flat_map(|p| (0..=order - p).map(move |q| (p, q)))
            .filter_map(|(p, q)| header.float(&format!("{axis}_{p}_{q}")).map(|c| (p, q, c)))
            .filter(|term| term.2 != 0.0)
            .collect()
    };
    let sip = Sip { a: terms("A"), b: terms("B") };
    (!sip.a.is_empty() || !sip.b.is_empty()).then_some(sip)
}

/// Wert und Ableitungen eines SIP-Polynoms.
struct Polynomial {
    value: f64,
    by_u: f64,
    by_v: f64,
}

fn polynomial(terms: &[Term], u: f64, v: f64) -> Polynomial {
    let mut result = Polynomial { value: 0.0, by_u: 0.0, by_v: 0.0 };
    for &(p, q, c) in terms {
        let (p, q) = (i32::from(p), i32::from(q));
        result.value += c * u.powi(p) * v.powi(q);
        if p > 0 {
            result.by_u += c * f64::from(p) * u.powi(p - 1) * v.powi(q);
        }
        if q > 0 {
            result.by_v += c * f64::from(q) * u.powi(p) * v.powi(q - 1);
        }
    }
    result
}

/// Bringt einen Winkel nach 0..360. `rem_euclid` allein rundet winzige negative Werte auf genau 360.
pub(crate) fn wrap_degrees(angle: f64) -> f64 {
    let wrapped = angle.rem_euclid(360.0);
    if wrapped >= 360.0 { 0.0 } else { wrapped }
}

/// Punkt der Tangentialebene (Radiant) nach (RA, Dec) in Grad. `(NaN, NaN)` bei nicht endlichen Werten.
fn tangent_to_sky(xi: f64, eta: f64, center: [f64; 2]) -> (f64, f64) {
    if !xi.is_finite()
        || !eta.is_finite()
        || !center[0].is_finite()
        || !(-90.0..=90.0).contains(&center[1])
    {
        return (f64::NAN, f64::NAN);
    }
    let (sin0, cos0) = (center[1] * DEG).sin_cos();
    let denominator = cos0 - eta * sin0;
    let ra = center[0] + xi.atan2(denominator) / DEG;
    let dec = (sin0 + eta * cos0).atan2(xi.hypot(denominator)) / DEG;
    (wrap_degrees(ra), dec)
}

/// (RA, Dec) in Grad nach Tangentialebene (Radiant). `None` ab 80° Abstand vom Referenzpunkt
/// sowie bei nicht endlichen Koordinaten oder `|Dec| > 90°`.
fn sky_to_tangent(ra: f64, dec: f64, center: [f64; 2]) -> Option<(f64, f64)> {
    if !ra.is_finite()
        || !(-90.0..=90.0).contains(&dec)
        || !center[0].is_finite()
        || !(-90.0..=90.0).contains(&center[1])
    {
        return None;
    }
    let (sin0, cos0) = (center[1] * DEG).sin_cos();
    let (sin_d, cos_d) = (dec * DEG).sin_cos();
    let (sin_r, cos_r) = ((ra - center[0]) * DEG).sin_cos();
    let cos_c = sin0 * sin_d + cos0 * cos_d * cos_r;
    (cos_c > 0.1736).then(|| (cos_d * sin_r / cos_c, (cos0 * sin_d - sin0 * cos_d * cos_r) / cos_c))
}

/// Löst ein 3x3-Gleichungssystem (Cramersche Regel).
fn solve3(m: [[f64; 3]; 3], rhs: [f64; 3]) -> Option<[f64; 3]> {
    let det3 = |a: [[f64; 3]; 3]| {
        a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
    };
    let det = det3(m);
    if det.abs() < 1e-12 {
        return None;
    }
    let mut result = [0.0; 3];
    for (col, slot) in result.iter_mut().enumerate() {
        let mut replaced = m;
        for row in 0..3 {
            replaced[row][col] = rhs[row];
        }
        *slot = det3(replaced) / det;
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_up_describes_the_same_sky() {
        // Dieselbe Datei, einmal mit oberster Zeile zuerst gespeichert: Bildpunkte am Bildschirm bleiben gleich.
        let mut top_down = with_sip();
        top_down.top_down = true;
        let flipped = top_down.bottom_up();
        assert!(!flipped.top_down);
        for (column, row) in [(0.0, 0.0), (2160.0, 0.0), (1080.0, 1920.0), (17.5, 3800.25), (2000.0, 3840.0)] {
            let (a, b) = (top_down.image_to_sky(column, row), flipped.image_to_sky(column, row));
            assert!(separation_deg(a, b) * 3600.0 < 1e-6, "({column}, {row}): {a:?} gegen {b:?}");
            let back = flipped.sky_to_image(a.0, a.1).expect("im Bild");
            assert!((back.0 - column).abs() < 1e-6 && (back.1 - row).abs() < 1e-6, "{back:?}");
        }
        assert_eq!(with_sip().bottom_up(), with_sip());
    }

    /// Lösung eines echten Siril-Bildes (Flammensternnebel, 2160x3840, SIP Ordnung 3).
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

    fn assert_close(a: (f64, f64), b: (f64, f64), tolerance: f64) {
        assert!((a.0 - b.0).abs() < tolerance && (a.1 - b.1).abs() < tolerance, "{a:?} != {b:?}");
    }

    /// Positionen aus dem Sternkatalog, Pixel im echten Bild gemessen (00-geprueft.md).
    #[test]
    fn known_stars_land_on_their_pixels() {
        let wcs = with_sip();
        for (name, ra, dec, pixel) in [
            ("14 Aur", 78.851642, 32.6876, (1338.0, 305.0)),
            ("AE Aur", 79.075622, 34.312318, (1126.0, 1892.0)),
            ("16 Aur", 79.544065, 33.371602, (759.0, 966.0)),
            ("19 Aur", 80.003837, 33.958054, (379.0, 1536.0)),
        ] {
            let found = wcs.sky_to_pixel(ra, dec).unwrap();
            let distance = (found.0 - pixel.0).hypot(found.1 - pixel.1);
            assert!(distance < 1.5, "{name}: {found:?} statt {pixel:?}");
        }
    }

    #[test]
    fn round_trip_is_exact_even_in_the_corners() {
        let wcs = with_sip();
        for (x, y) in [(0.5, 0.5), (2160.5, 0.5), (2160.5, 3840.5), (0.5, 3840.5), (1000.0, 2500.0)] {
            let (ra, dec) = wcs.pixel_to_sky(x, y);
            assert_close(wcs.sky_to_pixel(ra, dec).unwrap(), (x, y), 1e-6);
        }
    }

    #[test]
    fn image_points_count_from_the_top_left() {
        let wcs = with_sip();
        let top = wcs.image_to_sky(1080.0, 0.0);
        let bottom = wcs.image_to_sky(1080.0, 3840.0);
        assert!(top.1 > bottom.1, "Norden muss oben sein");
        assert_close(wcs.sky_to_image(top.0, top.1).unwrap(), (1080.0, 0.0), 1e-6);

        let top_down = Wcs { top_down: true, ..with_sip() };
        assert_close(top_down.image_to_sky(10.0, 20.0), top_down.pixel_to_sky(10.5, 20.5), 1e-12);
    }

    #[test]
    fn describes_the_field() {
        let wcs = with_sip();
        assert!((wcs.scale_arcsec() - 3.68).abs() < 0.01);
        let (w, h) = wcs.field_deg();
        assert!((w - 2.21).abs() < 0.01 && (h - 3.92).abs() < 0.02);
        assert!(wcs.north_angle_deg().abs() < 1.5);
        assert!(!wcs.mirrored());
        assert!(wcs.contains(79.1318, 34.3421));
        assert!(!wcs.contains(85.0, 34.3421));
        assert_eq!(wcs.footprint(4).len(), 16);
    }

    #[test]
    fn north_angle_follows_the_rotation() {
        let (s, c) = (30.0 * DEG).sin_cos();
        let scale = 0.001;
        // Norden zeigt 30° gegen den Uhrzeigersinn: Dec wächst nach oben und nach links.
        let wcs = Wcs { cd: [[-scale * c, -scale * s], [-scale * s, scale * c]], sip: None, ..with_sip() };
        assert!((wcs.north_angle_deg() - 30.0).abs() < 0.1, "{}", wcs.north_angle_deg());
    }

    #[test]
    fn resizing_keeps_sky_positions() {
        let wcs = with_sip();
        let small = wcs.resized(1080, 1920);
        for (x, y) in [(0.0, 0.0), (700.0, 100.0), (1080.0, 1920.0)] {
            let distance = separation_deg(small.image_to_sky(x, y), wcs.image_to_sky(x * 2.0, y * 2.0));
            assert!(distance * 3600.0 < 0.001, "{distance}");
        }
    }

    #[test]
    fn linear_approximation_stays_within_two_pixels() {
        let wcs = with_sip();
        let linear = wcs.without_sip();
        assert!(linear.sip.is_none());
        for i in 0..=10 {
            for j in 0..=10 {
                let (x, y) = (f64::from(i) * 216.0, f64::from(j) * 384.0);
                let distance = separation_deg(wcs.image_to_sky(x, y), linear.image_to_sky(x, y));
                assert!(distance * 3600.0 / wcs.scale_arcsec() < 2.0, "{x},{y}: {distance}");
            }
        }
    }

    #[test]
    fn works_across_zero_hours_and_near_the_pole() {
        for crval in [[359.95, 10.0], [120.0, 89.2]] {
            let wcs = Wcs { crval, sip: None, ..with_sip() };
            for (x, y) in [(1.0, 1.0), (2160.0, 3840.0), (300.0, 3000.0)] {
                let (ra, dec) = wcs.pixel_to_sky(x, y);
                assert!((0.0..360.0).contains(&ra));
                assert_close(wcs.sky_to_pixel(ra, dec).unwrap(), (x, y), 1e-5);
            }
        }
        assert_eq!(with_sip().sky_to_pixel(259.0, -34.0), None);
    }

    #[test]
    fn separation_matches_known_distances() {
        assert!((separation_deg((0.0, 0.0), (90.0, 0.0)) - 90.0).abs() < 1e-9);
        assert!((separation_deg((359.5, 0.0), (0.5, 0.0)) - 1.0).abs() < 1e-9);
    }

    /// Die folgenden Fälle stammen aus der unabhängigen Prüfung.
    #[test]
    fn cropped_images_keep_their_distortion() {
        let full = with_sip();
        // Obere rechte Ecke: Der Referenzpunkt liegt weit außerhalb des Ausschnitts.
        let crop = Wcs { width: 600, height: 600, crpix: [-479.5, -1319.5], ..full.clone() };
        for (x, y) in [(1.0, 1.0), (300.5, 300.5), (600.0, 600.0)] {
            let (ra, dec) = crop.pixel_to_sky(x, y);
            assert_close(crop.sky_to_pixel(ra, dec).unwrap(), (x, y), 1e-6);
            assert_close(full.sky_to_pixel(ra, dec).unwrap(), (x + 1560.0, y + 3240.0), 1e-6);
        }
        assert!((crop.north_angle_deg() - 1.52).abs() < 0.1, "{}", crop.north_angle_deg());
    }

    #[test]
    fn strong_distortion_converges_or_falls_back_to_linear() {
        let base = Wcs { width: 2000, height: 2000, crval: [10.0, 0.0], ..with_sip() };
        let scale = [[-0.001, 0.0], [0.0, 0.001]];
        // Kissenförmig: lösbar, obwohl einfaches Einsetzen hier endlos pendelt.
        let pincushion = Wcs {
            crpix: [0.5, 1000.5],
            cd: scale,
            sip: Some(Sip { a: vec![(3, 0, 1e-7)], b: vec![] }),
            ..base.clone()
        };
        let (ra, dec) = pincushion.pixel_to_sky(2000.5, 1000.5);
        assert_close(pincushion.sky_to_pixel(ra, dec).unwrap(), (2000.5, 1000.5), 1e-6);
        // Tonnenförmig und jenseits des Umkehrpunkts: keine Lösung, also lineare Näherung.
        let barrel = Wcs {
            crpix: [1000.5, 1000.5],
            cd: scale,
            sip: Some(Sip { a: vec![(3, 0, -2e-8)], b: vec![] }),
            ..base
        };
        let linear = Wcs { sip: None, ..barrel.clone() };
        let (ra, dec) = linear.pixel_to_sky(3750.5, 1000.5);
        assert_close(barrel.sky_to_pixel(ra, dec).unwrap(), (3750.5, 1000.5), 1e-6);
    }

    #[test]
    fn right_ascension_never_reaches_360() {
        let wcs = Wcs {
            crval: [0.0, 10.0],
            crpix: [100.0, 100.0],
            cd: [[-0.001, 0.0], [0.0, 0.001]],
            sip: None,
            ..with_sip()
        };
        assert!((0.0..360.0).contains(&wcs.pixel_to_sky(100.0 + 1e-13, 100.0).0));
        assert_eq!(wrap_degrees(-1e-16), 0.0);
        assert!(separation_deg((f64::NAN, 0.0), (10.0, 20.0)).is_nan());
    }

    #[test]
    fn field_respects_both_axes_and_degenerate_input_is_harmless() {
        let wcs =
            Wcs { width: 1000, height: 1000, cd: [[-0.001, 0.0], [0.0, 0.004]], sip: None, ..with_sip() };
        assert_close(wcs.field_deg(), (1.0, 4.0), 1e-12);
        let flat = Wcs { cd: [[0.0, 0.0], [0.0, 0.001]], ..wcs.clone() };
        assert_eq!(flat.sky_to_pixel(79.0, 34.0), None);
        assert!(wcs.resized(0, 0).cd.iter().flatten().all(|value| value.is_finite()));
        let collapsed = Wcs { sip: Some(Sip { a: vec![(1, 0, -1.0)], b: vec![] }), ..wcs };
        assert!(collapsed.without_sip().crpix.iter().all(|value| value.is_finite()));
    }

    fn header(cards: &[&str]) -> (Header, Layout) {
        let mut text = String::new();
        for card in [
            "SIMPLE  =                    T",
            "BITPIX  =                  -32",
            "NAXIS   =                    2",
        ]
        .iter()
        .chain(&["NAXIS1  =                  200", "NAXIS2  =                  200"])
        .chain(cards)
        .chain(&["END"])
        {
            text.push_str(&format!("{card:<80}"));
        }
        let header = Header::parse(format!("{text:<2880}").as_bytes()).unwrap();
        let layout = Layout::from_header(&header).unwrap();
        (header, layout)
    }

    #[test]
    fn older_and_unusual_headers_are_understood() {
        let solve = |cards: &[&str]| {
            let (header, layout) = header(cards);
            Wcs::from_header(&header, &layout)
        };
        // Vertauschte Achsen mit CROTA1 = 30°.
        let swapped = solve(&[
            "CTYPE1  = 'DEC--TAN'",
            "CTYPE2  = 'RA---TAN'",
            "CRVAL1  = 0.0",
            "CRVAL2  = 0.0",
            "CRPIX1  = 100.0",
            "CRPIX2  = 100.0",
            "CDELT1  = 0.001",
            "CDELT2  = -0.001",
            "CROTA1  = 30.0",
        ])
        .unwrap();
        assert_close(swapped.pixel_to_sky(101.0, 100.0), (359.9995, 0.000_866_025), 1e-8);

        let pole = [
            "CRVAL1  = 0.0",
            "CRVAL2  = 90.0",
            "CRPIX1  = 100.0",
            "CRPIX2  = 100.0",
            "CDELT1  = -0.01",
            "CDELT2  = 0.01",
        ];
        let at_pole =
            solve(&[&["CTYPE1  = 'RA---TAN'", "CTYPE2  = 'DEC--TAN'"], &pole[..]].concat()).unwrap();
        let (ra, dec) = at_pole.pixel_to_sky(100.0, 101.0);
        assert!(separation_deg((ra, dec), (0.0, 89.99)) < 1e-9, "{ra} {dec}");

        // Stehengebliebene SIP-Werte zählen nur mit der Endung -SIP, fremde Endungen gar nicht.
        let leftovers = ["A_ORDER =                    2", "A_2_0   = 1.0E-4"];
        let with = |kind: &str| {
            let types = [format!("CTYPE1  = 'RA---TAN{kind}'"), format!("CTYPE2  = 'DEC--TAN{kind}'")];
            solve(&[&[types[0].as_str(), types[1].as_str()], &pole[..], &leftovers[..]].concat())
        };
        assert!(with("").unwrap().sip.is_none());
        assert!(with("-SIP").unwrap().sip.is_some());
        assert!(with("-XXX").is_none());
    }

    #[test]
    fn out_of_range_and_non_finite_sky_coordinates_are_rejected() {
        let wcs = with_sip();
        // Polnahe Referenzpunkte, damit cos_c ohne Bereichsprüfung über 0.1736 läge.
        let north_pole = Wcs { crval: [0.0, 85.0], sip: None, ..wcs.clone() };
        let south_pole = Wcs { crval: [0.0, -85.0], sip: None, ..wcs.clone() };

        assert_eq!(north_pole.sky_to_pixel(0.0, 95.0), None);
        assert_eq!(north_pole.sky_to_image(0.0, 95.0), None);
        assert!(!north_pole.contains(0.0, 95.0));
        assert_eq!(south_pole.sky_to_pixel(0.0, -120.0), None);
        assert_eq!(south_pole.sky_to_image(0.0, -120.0), None);
        assert!(!south_pole.contains(0.0, -120.0));

        assert!(north_pole.sky_to_pixel(0.0, 90.0).is_some());
        assert!(south_pole.sky_to_pixel(0.0, -90.0).is_some());
        assert!((separation_deg((0.0, 90.0), (0.0, -90.0)) - 180.0).abs() < 1e-9);

        for (ra, dec) in [
            (79.13, 95.0),
            (79.13, -120.0),
            (f64::NAN, 34.34),
            (79.13, f64::NAN),
            (f64::INFINITY, 34.34),
            (f64::NEG_INFINITY, 34.34),
            (79.13, f64::INFINITY),
            (79.13, f64::NEG_INFINITY),
        ] {
            assert_eq!(wcs.sky_to_pixel(ra, dec), None, "({ra}, {dec})");
            assert_eq!(wcs.sky_to_image(ra, dec), None, "({ra}, {dec})");
            assert!(!wcs.contains(ra, dec), "({ra}, {dec})");
            assert!(separation_deg((ra, dec), (79.13, 34.34)).is_nan(), "a=({ra}, {dec})");
            assert!(separation_deg((79.13, 34.34), (ra, dec)).is_nan(), "b=({ra}, {dec})");
        }
    }

    #[test]
    fn huge_sip_pixel_coordinates_remain_safe() {
        let wcs = with_sip();
        let (ra, dec) = wcs.pixel_to_sky(1e9, 1e9);
        assert!(!wcs.contains(ra, dec));
        assert_eq!(wcs.sky_to_pixel(ra, dec), None);

        let far = Wcs { crpix: [-1e9, -1e9], ..wcs.clone() };
        assert_eq!(far.footprint(2).len(), 8);
        assert!(!far.contains(ra, dec));
        assert!(!far.contains(far.crval[0], far.crval[1]));
        assert!(far.north_angle_deg().is_finite());
        let far_linear = far.without_sip();
        assert!(far_linear.sip.is_none());
        assert!(far_linear.crpix.iter().all(|v| v.is_finite()));

        // Bei 1e110 läuft das kubische SIP-Polynom in f64 zu ±inf/NaN über.
        let (nan_ra, nan_dec) = wcs.pixel_to_sky(1e110, 1e110);
        assert!(nan_ra.is_nan() && nan_dec.is_nan());
        assert!(!wcs.contains(nan_ra, nan_dec));

        let overflow = Wcs { crpix: [-1e110, -1e110], ..wcs.clone() };
        let fp = overflow.footprint(2);
        assert_eq!(fp.len(), 8);
        assert!(fp.iter().all(|(r, d)| r.is_nan() && d.is_nan()));
        assert!(!overflow.contains(overflow.crval[0], overflow.crval[1]));
        assert!(!overflow.contains(nan_ra, nan_dec));
        assert_eq!(overflow.north_angle_deg(), 0.0);
        let fallback = overflow.without_sip();
        assert!(fallback.sip.is_none());
        assert_eq!(fallback.crpix, overflow.crpix);
        assert_eq!(fallback.cd, overflow.cd);

        // Einheitliche Vorzeichen erzeugen ±inf statt NaN in der Tangentialebene; auch das ergibt (NaN, NaN).
        let inf_sip = Wcs {
            cd: [[0.001, 0.0001], [0.0001, 0.001]],
            sip: Some(Sip { a: vec![(3, 0, 1e-10)], b: vec![(0, 3, 1e-10)] }),
            ..wcs
        };
        let (inf_ra, inf_dec) = inf_sip.pixel_to_sky(1e110, 1e110);
        assert!(inf_ra.is_nan() && inf_dec.is_nan());
        assert!(!inf_sip.contains(inf_ra, inf_dec));
    }
}
