//! Extras aus Phase 5: Nachtgrafik, Duplikate, Einstellungen für die AstroBin-Tabelle.

use crate::error::AppError;
use crate::state::AppState;
use astro_index::model::{DuplicateLights, ImageFile, LightQuery, LightSummary, NightChart};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Seek, SeekFrom};
use std::ops::RangeInclusive;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::State;

type Result<T> = std::result::Result<T, AppError>;

const ASTROBIN_SETTING: &str = "astrobin";
const AUTHOR_SETTING: &str = "urheber";
const MAX_AUTHOR_CHARS: usize = 80;
const POSTER_YEAR_RANGE: RangeInclusive<u16> = 1900..=2200;
const POSTER_MAX_BYTES: usize = 200_000;
/// Gleichzeitig gelesene Bilder beim Inhaltsvergleich von der SSD.
const SSD_READERS: usize = 4;
/// Gleich große Bilder, die sich schon an diesen Stellen unterscheiden, liest der Vergleich nicht ganz.
const SAMPLES: u64 = 4;
const SAMPLE_BYTES: u64 = 64 * 1024;

#[tauri::command(async)]
pub fn night_chart(state: State<'_, AppState>, project_id: i64, night: String) -> Result<NightChart> {
    Ok(state.library.night_chart(project_id, &night)?)
}

#[tauri::command(async)]
pub fn duplicate_lights(state: State<'_, AppState>) -> Result<Vec<DuplicateLights>> {
    Ok(state.library.duplicate_lights()?)
}

/// Bilddateien mit gleichem Inhalt, gefunden über BLAKE3 unter gleich großen Dateien. Liest nur.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdenticalImages {
    pub size_bytes: u64,
    pub files: Vec<ImageFile>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdenticalReport {
    pub groups: Vec<IdenticalImages>,
    /// Verglichene Dateien und gelesene Bytes.
    pub compared: u32,
    pub bytes_read: u64,
    /// Dateien, die sich nicht lesen ließen.
    pub unreadable: Vec<String>,
}

/// Vergleicht alle gleich großen Bilder nach Inhalt: erst Stichproben, und wo die übereinstimmen, jedes Byte.
#[tauri::command(async)]
pub fn identical_images(state: State<'_, AppState>) -> Result<IdenticalReport> {
    if state.archive.running.load(Ordering::Acquire) {
        return Err(AppError::message("Während ein Auftrag läuft, vergleicht die App keine Bilder"));
    }
    let candidates = state.library.same_size_images()?;
    Ok(compare_images(candidates, |path| crate::quality::drive_of(path).1, hash_samples, hash_file))
}

/// Fasst gleich große Bilder mit gleichem Inhalt zusammen. Als gleich gilt nur, was `hash` ganz gelesen hat. Die
/// Funktionen sind Parameter, damit Tests ohne Dateien auskommen.
fn compare_images(
    candidates: Vec<ImageFile>,
    is_hdd: impl Fn(&Path) -> bool,
    sample: impl Fn(&Path) -> std::io::Result<[u8; 32]> + Sync,
    hash: impl Fn(&Path) -> std::io::Result<[u8; 32]> + Sync,
) -> IdenticalReport {
    let mut by_size: BTreeMap<u64, Vec<ImageFile>> = BTreeMap::new();
    for file in candidates {
        by_size.entry(file.size_bytes).or_default().push(file);
    }
    by_size.retain(|_, files| files.len() > 1);
    let files: Vec<ImageFile> = by_size.into_values().rev().flatten().collect();

    let mut bytes_read = 0u64;
    let mut problems: BTreeMap<usize, std::io::Error> = BTreeMap::new();
    let mut group = |indices: Vec<usize>, hashes: Vec<std::io::Result<[u8; 32]>>, limit: u64| {
        let mut same: HashMap<(u64, [u8; 32]), Vec<usize>> = HashMap::new();
        for (index, hash) in indices.into_iter().zip(hashes) {
            let size = files[index].size_bytes;
            match hash {
                Ok(hash) => {
                    bytes_read = bytes_read.saturating_add(size.min(limit));
                    same.entry((size, hash)).or_default().push(index);
                }
                Err(error) => _ = problems.insert(index, error),
            }
        }
        same.into_values().filter(|group| group.len() > 1).collect::<Vec<_>>()
    };
    let all: Vec<usize> = (0..files.len()).collect();
    let samples = hash_all(&files, &all, &is_hdd, sample);
    let mut alike: Vec<usize> = group(all, samples, SAMPLES * SAMPLE_BYTES).into_iter().flatten().collect();
    alike.sort_unstable();
    let hashes = hash_all(&files, &alike, &is_hdd, hash);
    let same = group(alike, hashes, u64::MAX);

    let compared = u32::try_from(files.len() - problems.len()).unwrap_or(u32::MAX);
    let unreadable =
        problems.into_iter().map(|(index, error)| format!("{}: {error}", files[index].path.display())).collect();
    let mut groups: Vec<IdenticalImages> = same
        .into_iter()
        .map(|group| IdenticalImages {
            size_bytes: files[group[0]].size_bytes,
            files: group.into_iter().map(|index| files[index].clone()).collect(),
        })
        .collect();
    groups.sort_by(|a, b| {
        b.size_bytes.cmp(&a.size_bytes).then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
    IdenticalReport { groups, compared, bytes_read, unreadable }
}

/// Prüfsummen der Dateien `wanted`, in dieser Reihenfolge. Von der SSD lesen mehrere zugleich, von Festplatten insgesamt nur einer,
/// denn dort kostet jeder weitere Leser Kopfbewegung.
fn hash_all(
    files: &[ImageFile],
    wanted: &[usize],
    is_hdd: impl Fn(&Path) -> bool,
    hash: impl Fn(&Path) -> std::io::Result<[u8; 32]> + Sync,
) -> Vec<std::io::Result<[u8; 32]>> {
    let mut known: HashMap<&Path, bool> = HashMap::new();
    let path = |place: usize| files[wanted[place]].path.as_path();
    let (hdd, ssd): (Vec<usize>, Vec<usize>) = (0..wanted.len()).partition(|&place| {
        let folder = path(place).parent().unwrap_or(path(place));
        *known.entry(folder).or_insert_with(|| is_hdd(folder))
    });
    let slots: Vec<OnceLock<std::io::Result<[u8; 32]>>> = wanted.iter().map(|_| OnceLock::new()).collect();
    let (next_hdd, next_ssd) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let work = |list: &[usize], next: &AtomicUsize| {
        while let Some(&place) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
            let _ = slots[place].set(hash(path(place)));
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| work(&hdd, &next_hdd));
        for _ in 0..SSD_READERS.min(ssd.len()) {
            scope.spawn(|| work(&ssd, &next_ssd));
        }
    });
    slots
        .into_iter()
        .map(|slot| slot.into_inner().unwrap_or_else(|| Err(std::io::Error::other("nicht gelesen"))))
        .collect()
}

/// Prüfsumme über gleichmäßig verteilte Stellen vom Anfang bis zum Ende der Datei.
fn hash_samples(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path)?;
    let last = file.metadata()?.len().saturating_sub(SAMPLE_BYTES);
    let mut hasher = blake3::Hasher::new();
    let mut buffer = Vec::new();
    for index in 0..SAMPLES {
        file.seek(SeekFrom::Start(last / (SAMPLES - 1) * index))?;
        buffer.clear();
        file.by_ref().take(SAMPLE_BYTES).read_to_end(&mut buffer)?;
        hasher.update(&buffer);
    }
    Ok(*hasher.finalize().as_bytes())
}

fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(*hasher.finalize().as_bytes())
}

/// Einstellungen der AstroBin-Tabelle: AstroBin-Nummer je Filter (wie im Dateikopf, z. B. `LP`) und ob die
/// Sensortemperatur als `sensorCooling` mitgeht.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AstrobinSettings {
    pub filters: BTreeMap<String, String>,
    pub sensor_temperature: bool,
}

#[tauri::command(async)]
pub fn astrobin_settings(state: State<'_, AppState>) -> Result<AstrobinSettings> {
    let stored = state.library.setting(ASTROBIN_SETTING)?;
    Ok(stored.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
}

#[tauri::command(async)]
pub fn set_astrobin_settings(state: State<'_, AppState>, settings: AstrobinSettings) -> Result<()> {
    for (filter, id) in &settings.filters {
        if !id.is_empty() && !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(AppError::message(format!(
                "Die AstroBin-Nummer für {filter} besteht nur aus Ziffern, zum Beispiel aus der Adresse der Filterseite"
            )));
        }
    }
    let text = serde_json::to_string(&settings).map_err(|error| AppError::message(error.to_string()))?;
    Ok(state.library.set_setting(ASTROBIN_SETTING, &text)?)
}

#[tauri::command(async)]
pub fn light_summaries(state: State<'_, AppState>, queries: Vec<LightQuery>) -> Result<Vec<LightSummary>> {
    Ok(state.library.light_summaries(&queries)?)
}

/// Name fürs Copyright auf Tafeln und Postern. `None`: noch nie eingetragen.
#[tauri::command(async)]
pub fn author_name(state: State<'_, AppState>) -> Result<Option<String>> {
    Ok(state.library.setting(AUTHOR_SETTING)?)
}

#[tauri::command(async)]
pub fn set_author_name(state: State<'_, AppState>, name: String) -> Result<()> {
    let name = name.trim();
    if name.chars().count() > MAX_AUTHOR_CHARS || name.chars().any(char::is_control) {
        return Err(AppError::message(format!("Der Name darf höchstens {MAX_AUTHOR_CHARS} Zeichen lang sein")));
    }
    Ok(state.library.set_setting(AUTHOR_SETTING, name)?)
}

/// Angaben des Nutzers zum Poster eines Jahres, so wie die Oberfläche sie gespeichert hat, oder `None`.
#[tauri::command(async)]
pub fn poster_settings(state: State<'_, AppState>, year: u16) -> Result<Option<serde_json::Value>> {
    let key = poster_setting_key(year)?;
    let stored = state.library.setting(&key)?;
    Ok(stored.as_deref().and_then(parse_poster_settings))
}

#[tauri::command(async)]
pub fn set_poster_settings(state: State<'_, AppState>, year: u16, settings: serde_json::Value) -> Result<()> {
    let key = poster_setting_key(year)?;
    let text = validate_poster_settings(&settings)?;
    Ok(state.library.set_setting(&key, &text)?)
}

fn poster_setting_key(year: u16) -> Result<String> {
    if !POSTER_YEAR_RANGE.contains(&year) {
        return Err(AppError::message(format!(
            "Ungültiges Jahr {year} für das Poster, erlaubt sind {} bis {}",
            POSTER_YEAR_RANGE.start(),
            POSTER_YEAR_RANGE.end()
        )));
    }
    Ok(format!("poster-{year}"))
}

fn validate_poster_settings(settings: &serde_json::Value) -> Result<String> {
    if !settings.is_object() {
        return Err(AppError::message("Posterangaben müssen ein JSON-Objekt sein"));
    }
    let text = serde_json::to_string(settings).map_err(|error| AppError::message(error.to_string()))?;
    if text.len() > POSTER_MAX_BYTES {
        return Err(AppError::message(format!(
            "Posterangaben sind zu groß ({} Bytes, erlaubt sind höchstens {POSTER_MAX_BYTES} Bytes)",
            text.len()
        )));
    }
    Ok(text)
}

fn parse_poster_settings(text: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(text).ok().filter(serde_json::Value::is_object)
}

/// Speichert ein fertiges Exportbild (PNG oder JPG) aus der Oberfläche. Die Bytes kommen als roher Inhalt der Anfrage,
/// der Zielpfad URL-kodiert im Kopf `x-pfad`. Eine vorhandene Datei wird nie überschrieben.
#[tauri::command(async)]
pub fn save_export(request: tauri::ipc::Request<'_>) -> Result<String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(AppError::message("Exportbild fehlt"));
    };
    let encoded = request
        .headers()
        .get("x-pfad")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::message("Zielpfad fehlt"))?;
    let path = std::path::PathBuf::from(
        percent_decode(encoded).ok_or_else(|| AppError::message("Zielpfad ungültig"))?,
    );
    let extension = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(extension.as_str(), "png" | "jpg" | "jpeg") || !path.is_absolute() {
        return Err(AppError::message("Exportiert wird nur als PNG oder JPG an einen vollständigen Pfad"));
    }
    write_new(&path, bytes)?;
    Ok(path.display().to_string())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::message(format!(
                "{} gibt es schon. Die App überschreibt nichts, bitte einen anderen Namen wählen.",
                path.display()
            ))
        } else {
            AppError::message(format!("{} nicht anlegbar: {error}", path.display()))
        }
    })?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if let Err(error) = written {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(AppError::message(format!("{} nicht schreibbar: {error}", path.display())));
    }
    Ok(())
}

/// `%XX`-Folgen zu Bytes, dann UTF-8. Ungültige Folgen: `None`.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::{
        ImageFile, POSTER_MAX_BYTES, SAMPLE_BYTES, SAMPLES, SSD_READERS, compare_images, parse_poster_settings, percent_decode,
        poster_setting_key, validate_poster_settings,
    };
    use serde_json::json;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn image(image_id: i64, path: &str, size_bytes: u64) -> ImageFile {
        ImageFile { image_id, project_id: 1, path: path.into(), size_bytes, role: "final".into() }
    }

    /// Stichprobe, die alle Dateien für gleich hält. Dann entscheidet allein die volle Prüfsumme.
    fn same_sample(_: &Path) -> std::io::Result<[u8; 32]> {
        Ok([0; 32])
    }

    /// Ersatz für die Prüfsumme: Der Inhalt steht als Zahl am Ende des Dateinamens, `x` ist unlesbar.
    fn fake_hash(path: &Path) -> std::io::Result<[u8; 32]> {
        match path.to_string_lossy().rsplit('_').next().and_then(|text| text.parse().ok()) {
            Some(content) => Ok([content; 32]),
            None => Err(std::io::Error::other("kaputt")),
        }
    }

    #[test]
    fn identical_images_are_grouped_by_size_and_content_in_a_fixed_order() {
        let candidates = vec![
            image(1, r"E:\b\eins_1", 900),
            image(2, r"D:\b\zwei_1", 900),
            image(3, r"E:\a\eins_2", 900),
            image(4, r"D:\a\zwei_2", 900),
            image(5, r"E:\a\allein_3", 900),
            image(6, r"E:\a\defekt_x", 900),
            image(7, r"D:\a\defekt_x", 500),
            image(8, r"E:\a\klein_1", 500),
            image(9, r"E:\b\klein_1", 500),
            image(10, r"E:\b\ohne_partner_1", 100),
        ];
        for _ in 0..20 {
            let report = compare_images(candidates.clone(), |path| path.starts_with(r"D:"), same_sample, fake_hash);
            let groups: Vec<(u64, Vec<i64>)> = report
                .groups
                .iter()
                .map(|group| (group.size_bytes, group.files.iter().map(|file| file.image_id).collect()))
                .collect();
            assert_eq!(groups, [(900, vec![3, 4]), (900, vec![1, 2]), (500, vec![8, 9])]);
            let (samples, complete) = (6 * 900 + 3 * 500, 5 * 900 + 2 * 500);
            assert_eq!((report.compared, report.bytes_read), (7, samples + complete));
            assert_eq!(report.unreadable, [r"E:\a\defekt_x: kaputt", r"D:\a\defekt_x: kaputt"]);
        }
        let empty = compare_images(Vec::new(), |_| true, same_sample, fake_hash);
        assert_eq!((empty.groups.len(), empty.compared, empty.bytes_read, empty.unreadable.len()), (0, 0, 0, 0));
    }

    /// Verschiedene Stichproben ersparen das ganze Lesen. Gleiche beweisen nichts, da zählt der volle Inhalt.
    #[test]
    fn only_images_with_equal_samples_are_read_completely() {
        let size = 10 * SAMPLES * SAMPLE_BYTES;
        let candidates = vec![
            image(1, r"E:\gleich_1", size),
            image(2, r"E:\auch gleich_1", size),
            image(3, r"E:\anders in der Mitte_2", size),
            image(4, r"E:\ganz anders_9", size),
            image(5, r"E:\defekt am Anfang_x", size),
        ];
        let sample = |path: &Path| Ok([fake_hash(path)?[0] / 5; 32]);
        let read = Mutex::new(Vec::new());
        let hash = |path: &Path| {
            read.lock().expect("Liste").push(path.to_path_buf());
            fake_hash(path)
        };
        let report = compare_images(candidates, |_| false, sample, hash);
        let groups: Vec<Vec<i64>> =
            report.groups.iter().map(|group| group.files.iter().map(|file| file.image_id).collect()).collect();
        assert_eq!(groups, [[1, 2]]);
        assert_eq!(read.lock().expect("Liste").len(), 3);
        assert_eq!((report.compared, report.bytes_read), (4, 4 * SAMPLES * SAMPLE_BYTES + 3 * size));
        assert_eq!(report.unreadable, [r"E:\defekt am Anfang_x: kaputt"]);
    }

    #[test]
    fn hard_disks_get_one_reader_and_ssds_a_few() {
        let candidates: Vec<ImageFile> = (0..24)
            .map(|index| image(index, &format!(r"{}:\{index}\bild_{index}", if index % 2 == 0 { "D" } else { "E" }), 7))
            .collect();
        let (now, most) = ([const { AtomicUsize::new(0) }; 2], [const { AtomicUsize::new(0) }; 2]);
        let hash = |path: &Path| {
            let drive = usize::from(path.starts_with(r"E:"));
            most[drive].fetch_max(now[drive].fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(2));
            now[drive].fetch_sub(1, Ordering::SeqCst);
            fake_hash(path)
        };
        let report = compare_images(candidates, |path| path.starts_with(r"D:"), same_sample, hash);
        assert_eq!(report.compared, 24);
        assert_eq!(most[0].load(Ordering::SeqCst), 1);
        assert!(most[1].load(Ordering::SeqCst) <= SSD_READERS);
    }

    #[test]
    fn paths_with_umlauts_survive_the_header() {
        assert_eq!(
            percent_decode("E%3A%5CAstrofotos%5CH%C3%B6hlennebel%5Cinfotafel.png").as_deref(),
            Some(r"E:\Astrofotos\Höhlennebel\infotafel.png")
        );
        assert_eq!(percent_decode("a%2"), None);
        assert_eq!(percent_decode("%ZZ"), None);
        assert_eq!(percent_decode("%C3"), None);
    }

    #[test]
    fn poster_year_bounds_and_key_format() {
        assert_eq!(poster_setting_key(1900).expect("1900"), "poster-1900");
        assert_eq!(poster_setting_key(2026).expect("2026"), "poster-2026");
        assert_eq!(poster_setting_key(2200).expect("2200"), "poster-2200");
        assert!(poster_setting_key(0).is_err());
        assert!(poster_setting_key(1899).is_err());
        assert!(poster_setting_key(2201).is_err());
        assert!(poster_setting_key(u16::MAX).is_err());
    }

    #[test]
    fn poster_settings_must_be_object_within_size_limit() {
        assert_eq!(validate_poster_settings(&json!({})).expect("leeres Objekt"), "{}");
        let sample = json!({ "title": "Jahresposter 2026", "columns": 5, "hidden": [1, 2] });
        let encoded = validate_poster_settings(&sample).expect("gültiges Objekt");
        assert_eq!(parse_poster_settings(&encoded), Some(sample));

        for invalid in [json!(null), json!(true), json!(42), json!("text"), json!([1, 2])] {
            assert!(validate_poster_settings(&invalid).is_err(), "hätte abgelehnt werden müssen: {invalid}");
        }

        // `{"a":""}` belegt 8 Bytes Rahmen.
        let exact = json!({ "a": "x".repeat(POSTER_MAX_BYTES - 8) });
        let exact_text = validate_poster_settings(&exact).expect("exakt 200.000 Bytes");
        assert_eq!(exact_text.len(), POSTER_MAX_BYTES);

        let one_over = json!({ "a": "x".repeat(POSTER_MAX_BYTES - 7) });
        assert!(validate_poster_settings(&one_over).is_err());

        // Umlaute zählen in Bytes (2 Bytes je Zeichen), nicht in Zeichen.
        let umlauts_over = json!({ "a": "ä".repeat(POSTER_MAX_BYTES / 2) });
        assert!(validate_poster_settings(&umlauts_over).is_err());
    }

    #[test]
    fn corrupt_or_non_object_stored_poster_settings_yield_none() {
        assert_eq!(parse_poster_settings(""), None);
        assert_eq!(parse_poster_settings("{kaputt"), None);
        assert_eq!(parse_poster_settings("null"), None);
        assert_eq!(parse_poster_settings("true"), None);
        assert_eq!(parse_poster_settings("42"), None);
        assert_eq!(parse_poster_settings("\"text\""), None);
        assert_eq!(parse_poster_settings("[1, 2]"), None);
        assert_eq!(parse_poster_settings("{\"ok\":true}"), Some(json!({ "ok": true })));
    }
}
