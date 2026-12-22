//! Einzelaufnahmen für die Durchsicht: Vorschau mit gemeinsamer Helligkeit und Sternlupe. Beides nur lesend.

use crate::error::AppError;
use crate::state::AppState;
use astro_fits::{
    CropStretch, FitsImage, PreviewOptions, PreviewStretch, RowOrder, StretchParams, autostretch, channel_stats,
    crop_stretch, star_crops,
};
use astro_index::{IndexedFile, Library};
use astro_quality::{QualityConfig, StarSpot, bright_stars, luminance_plane, match_stars};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

type Result<T> = std::result::Result<T, AppError>;

/// Sterne je Aufnahme, aus denen die Paare entstehen.
const STARS: usize = 60;
/// Ausschnitte nebeneinander in der Lupe.
const CROPS: usize = 3;
/// Kantenlänge eines Ausschnitts im Farbbild halber Größe, beim Seestar rund 200 Bogensekunden.
const CROP_SIDE: u32 = 27;
/// Vergleichsaufnahmen im Speicher. Mehr als eine je Nacht und Filter braucht eine Durchsicht nicht.
const REFERENCES: usize = 12;

/// Bilder für den Filmstreifen, die gleichzeitig entstehen. Jedes liest eine ganze Aufnahme (16 MB): Mehr auf einmal
/// bremsten das große Bild aus und brächten eine Festplatte ins Stocken.
const THUMBNAILS_AT_ONCE: usize = 2;

/// Vergleichsaufnahmen, die schon gelesen sind.
pub struct LightCache {
    references: Mutex<VecDeque<(IndexedFile, Arc<Reference>)>>,
    thumbnail_slots: (Mutex<usize>, Condvar),
}

impl Default for LightCache {
    fn default() -> LightCache {
        LightCache { references: Mutex::default(), thumbnail_slots: (Mutex::new(THUMBNAILS_AT_ONCE), Condvar::new()) }
    }
}

/// Platz in der Reihe für ein kleines Bild, gibt sich beim Verwerfen wieder frei.
struct Slot<'a>(&'a (Mutex<usize>, Condvar));

impl<'a> Slot<'a> {
    fn wait(slots: &'a (Mutex<usize>, Condvar)) -> Slot<'a> {
        let mut free = lock(&slots.0);
        while *free == 0 {
            free = slots.1.wait(free).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        *free -= 1;
        Slot(slots)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *lock(&self.0.0) += 1;
        self.0.1.notify_one();
    }
}

struct Reference {
    /// Autostretch für die Vorschau. Alle Aufnahmen einer Reihe bekommen denselben, sonst sähe eine mit hellem Himmel
    /// aus wie jede andere.
    stretch: StretchParams,
    crop: CropStretch,
    stars: Vec<StarSpot>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl LightCache {
    fn reference(&self, file: &IndexedFile) -> Result<Arc<Reference>> {
        if let Some((_, found)) = lock(&self.references).iter().find(|(known, _)| known == file) {
            return Ok(Arc::clone(found));
        }
        let image = FitsImage::open(&file.path)?;
        let stats = match image.debayer_half() {
            Some(planar) => {
                let planar = planar?;
                (0..planar.channels).map(|index| channel_stats(planar.channel(index))).collect()
            }
            None => (0..image.layout().channels)
                .map(|index| image.channel_sample(index, 1_000_000).map(|values| channel_stats(&values)))
                .collect::<std::result::Result<Vec<_>, _>>()?,
        };
        let reference = Arc::new(Reference {
            stretch: autostretch(&stats, false),
            crop: crop_stretch(&image)?,
            stars: stars(&image)?,
        });
        let mut references = lock(&self.references);
        references.retain(|(known, _)| known.path != file.path);
        references.push_back((file.clone(), Arc::clone(&reference)));
        while references.len() > REFERENCES {
            references.pop_front();
        }
        Ok(reference)
    }

    /// JPG einer Einzelaufnahme, gestreckt wie die Vergleichsaufnahme.
    pub fn render(&self, library: &Library, light_id: i64, reference_id: i64, size: u32) -> Result<Vec<u8>> {
        let _slot = (size <= 320).then(|| Slot::wait(&self.thumbnail_slots));
        let reference = self.reference(&library.current_light(reference_id)?)?;
        let image = FitsImage::open(&library.current_light(light_id)?.path)?;
        let options = PreviewOptions { max_side: size, stretch: PreviewStretch::Fixed(reference.stretch) };
        Ok(astro_fits::encode_jpeg(&astro_fits::fits_preview(&image, options)?, 85)?)
    }
}

fn stars(image: &FitsImage) -> Result<Vec<StarSpot>> {
    let plane = luminance_plane(image).map_err(|error| AppError::message(error.to_string()))?;
    Ok(bright_stars(&plane, &QualityConfig::default(), STARS))
}

/// Dieselben Sterne in zwei Aufnahmen, stark vergrößert: Pixel als RGB, Ausschnitte nebeneinander.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Loupe {
    /// Größe der Datei in Pixeln und ob ihre erste Zeile auf dem Schirm unten liegt: Damit lässt sich eine gemessene
    /// Spur über die Vorschau zeichnen.
    file_width: u32,
    file_height: u32,
    bottom_up: bool,
    /// `false`: Keine gemeinsamen Sterne gefunden, jede Reihe zeigt die hellsten ihrer Aufnahme.
    same: bool,
    side: u32,
    reference: Crops,
    current: Crops,
}

/// Bild für ein Canvas, drei Bytes je Pixel. `count` 0: In dieser Aufnahme ist kein brauchbarer Stern.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Crops {
    count: u32,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

#[tauri::command(async)]
pub fn light_loupe(state: State<'_, AppState>, light_id: i64, reference_id: i64) -> Result<Loupe> {
    let reference_file = state.library.current_light(reference_id)?;
    let reference = state.lights.reference(&reference_file)?;
    let image = FitsImage::open(&state.library.current_light(light_id)?.path)?;
    let found = stars(&image)?;
    let pairs = match_stars(&reference.stars, &found);
    let same = !pairs.is_empty();
    let (left, right): (Vec<StarSpot>, Vec<StarSpot>) = if same {
        spread(&pairs, |pair| pair.0).into_iter().unzip()
    } else {
        (spread(&reference.stars, |star| *star), spread(&found, |star| *star))
    };
    let layout = image.layout();
    Ok(Loupe {
        file_width: layout.width,
        file_height: layout.height,
        bottom_up: layout.row_order == RowOrder::BottomUp,
        same,
        side: CROP_SIDE,
        reference: crops(&FitsImage::open(&reference_file.path)?, &left, &reference.crop)?,
        current: crops(&image, &right, &reference.crop)?,
    })
}

fn crops(image: &FitsImage, stars: &[StarSpot], stretch: &CropStretch) -> Result<Crops> {
    if stars.is_empty() {
        return Ok(Crops::default());
    }
    let centers: Vec<(f32, f32)> = stars.iter().map(|star| (star.x, star.y)).collect();
    let rgb = star_crops(image, &centers, CROP_SIDE, 1, stretch)?;
    Ok(Crops { count: stars.len() as u32, width: rgb.width, height: rgb.height, pixels: rgb.pixels })
}

/// Wählt helle Sterne aus verschiedenen Ecken: den hellsten, dann jeweils den, der von den gewählten am weitesten weg
/// liegt. So fällt auch auf, wenn nur ein Teil des Feldes unscharf ist.
fn spread<T: Copy>(items: &[T], star: impl Fn(&T) -> StarSpot) -> Vec<T> {
    let mut brightest: Vec<T> = items.to_vec();
    brightest.sort_by(|a, b| star(b).flux.total_cmp(&star(a).flux));
    brightest.truncate(STARS / 3);
    let mut chosen: Vec<T> = Vec::with_capacity(CROPS);
    while chosen.len() < CROPS {
        let distance = |item: &T| {
            let spot = star(item);
            chosen
                .iter()
                .map(|other| {
                    let other = star(other);
                    (spot.x - other.x).hypot(spot.y - other.y)
                })
                .fold(f32::INFINITY, f32::min)
        };
        let next = if chosen.is_empty() {
            brightest.first().copied()
        } else {
            brightest
                .iter()
                .map(|item| (*item, distance(item)))
                .filter(|(_, distance)| *distance > 0.0)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(item, _)| item)
        };
        let Some(next) = next else { break };
        chosen.push(next);
    }
    chosen
}

#[tauri::command(async)]
pub fn reveal_light(app: AppHandle, state: State<'_, AppState>, light_id: i64) -> Result<()> {
    let path = state.library.light_path(light_id)?;
    if !path.is_file() {
        return Err(AppError::message("Die Datei ist gerade nicht erreichbar"));
    }
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|error| AppError::message(format!("Explorer lässt sich nicht öffnen: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loupe_stars_come_from_different_corners() {
        let star = |x: f32, y: f32, flux: f32| StarSpot { x, y, flux };
        let field = [star(1000.0, 1000.0, 9.0), star(1010.0, 1005.0, 8.0), star(50.0, 60.0, 3.0), star(2000.0, 3500.0, 2.0)];
        let chosen = spread(&field, |star| *star);
        assert_eq!(chosen.len(), CROPS);
        assert_eq!((chosen[0].x, chosen[1].x, chosen[2].x), (1000.0, 2000.0, 50.0));
        assert_eq!(spread(&field[..1], |star| *star).len(), 1);
        assert!(spread(&[], |star: &StarSpot| *star).is_empty());
    }
}
