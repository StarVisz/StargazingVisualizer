//! Himmelsbilder zu den Zielen der Planung, genau im Bildfeld des Teleskops: `http://himmel.localhost/ziel/…`.
//!
//! Quelle ist der Ausschnittsdienst des CDS in Straßburg (hips2fits) mit demselben DSS2-Himmel, den auch das
//! Observatorium zeigt. Dort ist das HiPS `clonableOnce`, die Bilder dürfen also bleiben: Jedes wird einmal geladen und
//! liegt danach in `zielbilder` neben dem Index. Gesendet werden nur die Koordinaten des Ziels, nie der Standort.

use crate::net;
use astro_plan::DEFAULT_SCOPE;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, MutexGuard as StdMutexGuard};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

/// Fassung der Bilder (Himmel, Größe, Bildfeld). Wer sie ändert, erhöht die Zahl, alte Dateien räumt `open` weg.
const STYLE: u32 = 1;
const SERVICE: &str = "https://alasky.cds.unistra.fr/hips-image-services/hips2fits";
/// Unabhängiger zweiter Rechner desselben Dienstes.
const SERVICE_MIRROR: &str = "https://alaskybis.cds.unistra.fr/hips-image-services/hips2fits";
const SERVICES: [&str; 2] = [SERVICE, SERVICE_MIRROR];
/// Höchstens so viele gleichzeitige Anfragen an den Ausschnittsdienst.
const PARALLEL_REQUESTS: usize = 2;
/// Antwortet keiner der beiden Rechner, ruht das Laden so lange.
const PAUSE: Duration = Duration::from_secs(30);
const MIN_JPEG_BYTES: usize = 2 * 1024;
const MAX_JPEG_BYTES: usize = 2 * 1024 * 1024;

/// Mitte eines Ausschnitts in Tausendstel Grad (J2000). Gerundet, damit dasselbe Ziel immer dieselbe Datei trifft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CutoutKey {
    /// 0 bis 359.999
    ra_milli: u32,
    /// −90.000 bis 90.000
    dec_milli: i32,
    /// Kennung des Teleskops, dessen Bildfeld gezeigt wird.
    scope: &'static str,
}

/// Lange Seite der Bilder in Pixeln.
const LONG_SIDE_PX: f64 = 782.0;

impl CutoutKey {
    /// Liest den Teil hinter `/ziel/`, zum Beispiel `83.822_-5.391.jpg` oder `s50/83.822_-5.391.jpg`. Ohne Teleskop gilt
    /// das voreingestellte. Alles andere: `None`.
    pub fn parse(path: &str) -> Option<CutoutKey> {
        let (scope, name) = match path.split_once('/') {
            Some((id, name)) => (astro_plan::scope(id)?.id, name),
            None => (DEFAULT_SCOPE, path),
        };
        let stem = name.strip_suffix(".jpg")?;
        let (ra_str, dec_str) = stem.split_once('_')?;
        let ra = parse_milli(ra_str)?;
        let dec = parse_milli(dec_str)?;
        if !(0..360_000).contains(&ra) || !(-90_000..=90_000).contains(&dec) {
            return None;
        }
        let ra_milli = u32::try_from(ra).ok()?;
        Some(CutoutKey { ra_milli, dec_milli: dec, scope })
    }

    /// Dateiname im Bilderordner, mit Fassung. Das voreingestellte Teleskop steht nicht darin: So gelten die Bilder weiter,
    /// die es schon gab, bevor die App andere kannte.
    fn file_name(self) -> String {
        let ra = format_milli(false, self.ra_milli);
        let dec = format_milli(self.dec_milli < 0, self.dec_milli.unsigned_abs());
        let scope = if self.scope == DEFAULT_SCOPE { String::new() } else { format!("{}-", self.scope) };
        format!("ziel-v{STYLE}-{scope}{ra}_{dec}.jpg")
    }

    /// Anfrage an den Dienst.
    fn url(self, service: &str) -> String {
        let ra = format_milli(false, self.ra_milli);
        let dec = format_milli(self.dec_milli < 0, self.dec_milli.unsigned_abs());
        let (width_deg, height_deg) = astro_plan::scope(self.scope).unwrap_or_else(astro_plan::default_scope).field_deg;
        // `fov` meint bei hips2fits die längere Seite.
        let fov = width_deg.max(height_deg);
        let pixels = |side: f64| (side / fov * LONG_SIDE_PX).round();
        let (width, height) = (pixels(width_deg), pixels(height_deg));
        format!(
            "{service}?hips=CDS%2FP%2FDSS2%2Fcolor&width={width}&height={height}&fov={fov}&projection=TAN&coordsys=icrs&ra={ra}&dec={dec}&format=jpg"
        )
    }
}

struct KeyEntry {
    gate: Arc<AsyncMutex<()>>,
    waiters: usize,
}

struct KeyGuard<'a> {
    locks: &'a StdMutex<HashMap<CutoutKey, KeyEntry>>,
    key: CutoutKey,
    gate: Arc<AsyncMutex<()>>,
}

impl Drop for KeyGuard<'_> {
    fn drop(&mut self) {
        let mut map = lock_std(self.locks);
        if let Some(entry) = map.get_mut(&self.key) {
            entry.waiters -= 1;
            if entry.waiters == 0 {
                map.remove(&self.key);
                if map.is_empty() && map.capacity() > 64 {
                    map.shrink_to(0);
                }
            }
        }
    }
}

trait CutoutStore: Sync {
    fn read(&self, key: CutoutKey) -> impl Future<Output = Option<Vec<u8>>> + Send;
    fn write(&self, key: CutoutKey, bytes: Vec<u8>) -> impl Future<Output = Result<(), String>> + Send;
}

struct DiskStore {
    folder: PathBuf,
}

impl CutoutStore for DiskStore {
    fn read(&self, key: CutoutKey) -> impl Future<Output = Option<Vec<u8>>> + Send {
        let path = self.folder.join(key.file_name());
        async move {
            match tauri::async_runtime::spawn_blocking(move || read_valid_file(&path)).await {
                Ok(found) => found,
                Err(error) => {
                    eprintln!("Zielbild nicht lesbar: {error}");
                    None
                }
            }
        }
    }

    fn write(&self, key: CutoutKey, bytes: Vec<u8>) -> impl Future<Output = Result<(), String>> + Send {
        let folder = self.folder.clone();
        let file_name = key.file_name();
        async move {
            match tauri::async_runtime::spawn_blocking(move || write_atomic(&folder, &file_name, &bytes)).await {
                Ok(result) => result,
                Err(error) => Err(error.to_string()),
            }
        }
    }
}

pub struct Cutouts {
    folder: PathBuf,
    client: Option<reqwest::Client>,
    permits: Semaphore,
    key_locks: StdMutex<HashMap<CutoutKey, KeyEntry>>,
    paused_until: StdMutex<Option<Instant>>,
    /// Prüfläufe mit `STARGAZING_OFFLINE` oder nicht verfügbarer Client: nie ins Netz.
    never_online: bool,
    #[cfg(test)]
    waiter_joined: tokio::sync::Notify,
}

impl Cutouts {
    /// Legt nichts an: Der Ordner entsteht erst mit dem ersten Bild.
    pub fn open(data: &Path) -> Cutouts {
        let folder = data.join("zielbilder");
        cleanup_folder(&folder);
        let offline = std::env::var_os("STARGAZING_OFFLINE").is_some();
        let client = if offline {
            None
        } else {
            net::quick_client().inspect_err(|error| eprintln!("{error}")).ok()
        };
        let never_online = offline || client.is_none();
        Cutouts {
            folder,
            client,
            permits: Semaphore::new(PARALLEL_REQUESTS),
            key_locks: StdMutex::default(),
            paused_until: StdMutex::default(),
            never_online,
            #[cfg(test)]
            waiter_joined: tokio::sync::Notify::new(),
        }
    }

    /// Bild aus dem Ordner, sonst aus dem Netz. `None` ohne Verbindung, die Oberfläche zeigt dann eine Skizze.
    pub async fn image(&self, key: CutoutKey) -> Option<Vec<u8>> {
        let store = DiskStore { folder: self.folder.clone() };
        let client = self.client.as_ref();
        self.load_image(key, Instant::now, &store, move |url| async move {
            match client {
                Some(client) => fetch_http(client, &url).await,
                None => Err("Netzwerk nicht verfügbar".to_owned()),
            }
        })
        .await
    }

    async fn load_image<S, F, Fut>(
        &self,
        key: CutoutKey,
        now: impl Fn() -> Instant,
        store: &S,
        fetch: F,
    ) -> Option<Vec<u8>>
    where
        S: CutoutStore,
        F: Fn(String) -> Fut,
        Fut: Future<Output = Result<Vec<u8>, String>>,
    {
        if let Some(bytes) = store.read(key).await {
            return Some(bytes);
        }
        if self.never_online || self.is_paused(now()) {
            return None;
        }

        let key_guard = self.acquire_key(key);
        let _key_lock = key_guard.gate.lock().await;

        if let Some(bytes) = store.read(key).await {
            return Some(bytes);
        }
        if self.is_paused(now()) {
            return None;
        }

        let permit = self.permits.acquire().await.ok()?;
        if self.is_paused(now()) {
            return None;
        }

        let mut last_problem = String::new();
        let mut loaded = None;
        for service in SERVICES {
            let url = key.url(service);
            match fetch(url).await {
                Ok(bytes) if is_valid_jpeg(&bytes) => {
                    loaded = Some(bytes);
                    break;
                }
                Ok(_) => {
                    last_problem = "unerwarteter Inhalt".to_owned();
                }
                Err(problem) => {
                    last_problem = problem;
                }
            }
        }
        drop(permit);

        let Some(bytes) = loaded else {
            if self.begin_pause(now()) {
                eprintln!("Zielbilder gerade nicht ladbar ({last_problem}), Pause für {} s.", PAUSE.as_secs());
            }
            return None;
        };

        self.clear_pause();
        if let Err(error) = store.write(key, bytes.clone()).await {
            eprintln!("Zielbild nicht gespeichert: {error}");
        }
        Some(bytes)
    }

    fn acquire_key(&self, key: CutoutKey) -> KeyGuard<'_> {
        let mut map = lock_std(&self.key_locks);
        let entry = map.entry(key).or_insert_with(|| KeyEntry {
            gate: Arc::new(AsyncMutex::new(())),
            waiters: 0,
        });
        entry.waiters += 1;
        #[cfg(test)]
        let multiple = entry.waiters >= 2;
        let gate = Arc::clone(&entry.gate);
        drop(map);
        #[cfg(test)]
        if multiple {
            self.waiter_joined.notify_one();
        }
        KeyGuard { locks: &self.key_locks, key, gate }
    }

    fn is_paused(&self, now: Instant) -> bool {
        matches!(*lock_std(&self.paused_until), Some(until) if now < until)
    }

    /// Startet eine Pause, falls gerade keine läuft. Liefert `true`, wenn sie neu beginnt.
    fn begin_pause(&self, now: Instant) -> bool {
        let mut paused_until = lock_std(&self.paused_until);
        if matches!(*paused_until, Some(until) if now < until) {
            return false;
        }
        *paused_until = Some(now + PAUSE);
        true
    }

    fn clear_pause(&self) {
        *lock_std(&self.paused_until) = None;
    }
}

fn lock_std<T>(mutex: &StdMutex<T>) -> StdMutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn parse_milli(text: &str) -> Option<i32> {
    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole_str, frac_str) = match unsigned.split_once('.') {
        Some((whole, frac)) => (whole, Some(frac)),
        None => (unsigned, None),
    };
    if whole_str.is_empty() || whole_str.len() > 3 || !whole_str.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let whole: i32 = whole_str.parse().ok()?;
    let frac: i32 = match frac_str {
        None => 0,
        Some(frac) => {
            if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let value: i32 = frac.parse().ok()?;
            match frac.len() {
                1 => value * 100,
                2 => value * 10,
                3 => value,
                _ => return None,
            }
        }
    };
    let milli = whole * 1_000 + frac;
    Some(if negative { -milli } else { milli })
}

fn format_milli(negative: bool, abs_milli: u32) -> String {
    let sign = if negative && abs_milli > 0 { "-" } else { "" };
    format!("{sign}{}.{:03}", abs_milli / 1_000, abs_milli % 1_000)
}

fn is_valid_jpeg(bytes: &[u8]) -> bool {
    (MIN_JPEG_BYTES..=MAX_JPEG_BYTES).contains(&bytes.len())
        && bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        && bytes.ends_with(&[0xFF, 0xD9])
}

/// Datei nach eigenem Namensmuster mit anderer Fassung oder liegen gebliebene Teildatei.
fn should_remove(name: &str) -> bool {
    should_remove_for_style(name, STYLE)
}

fn should_remove_for_style(name: &str, current_style: u32) -> bool {
    let Some(rest) = name.strip_prefix("ziel-v") else {
        return false;
    };
    let Some((style_str, tail)) = rest.split_once('-') else {
        return false;
    };
    if style_str.is_empty()
        || (style_str.len() > 1 && style_str.starts_with('0'))
        || !style_str.bytes().all(|byte| byte.is_ascii_digit())
    {
        return false;
    }
    let Ok(style) = style_str.parse::<u32>() else {
        return false;
    };
    if let Some((base, suffix)) = tail.split_once(".teil") {
        return is_image_name(base)
            && !suffix.is_empty()
            && suffix.bytes().all(|byte| byte.is_ascii_digit());
    }
    is_image_name(tail) && style != current_style
}

/// `83.822_-5.391.jpg` oder mit Teleskop `s50-83.822_-5.391.jpg`.
fn is_image_name(tail: &str) -> bool {
    let name = tail.split_once('-').filter(|(id, _)| astro_plan::scope(id).is_some()).map_or(tail, |(_, name)| name);
    !name.contains('/') && CutoutKey::parse(name).is_some()
}

fn cleanup_folder(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let remove = entry.file_name().to_str().is_some_and(should_remove);
        if remove && let Err(error) = std::fs::remove_file(entry.path()) {
            eprintln!("Altes Zielbild nicht gelöscht: {error}");
        }
    }
}

fn read_valid_file(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    if !(MIN_JPEG_BYTES as u64..=MAX_JPEG_BYTES as u64).contains(&len) {
        return None;
    }
    let capacity = usize::try_from(len).ok()?;
    let mut bytes = Vec::with_capacity(capacity);
    file.take(MAX_JPEG_BYTES as u64 + 1).read_to_end(&mut bytes).ok()?;
    is_valid_jpeg(&bytes).then_some(bytes)
}

fn write_and_rename(partial: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(partial, target)
}

fn write_atomic(folder: &Path, file_name: &str, bytes: &[u8]) -> Result<(), String> {
    static NEXT_PARTIAL: AtomicU64 = AtomicU64::new(0);
    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let seq = NEXT_PARTIAL.fetch_add(1, Ordering::Relaxed);
    let partial = folder.join(format!("{file_name}.teil{seq}"));
    let target = folder.join(file_name);
    if let Err(error) = write_and_rename(&partial, &target, bytes) {
        let _ = std::fs::remove_file(&partial);
        return Err(error.to_string());
    }
    Ok(())
}

async fn fetch_http(client: &reqwest::Client, url: &str) -> Result<Vec<u8>, String> {
    let mut response = client.get(url).send().await.map_err(|error| net::offline(error).to_string())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!("Fehler {}", response.status().as_u16()));
    }
    if response.content_length().is_some_and(|len| len > MAX_JPEG_BYTES as u64) {
        return Err("Antwort zu groß".to_owned());
    }
    let initial = response
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map_or(0, |len| len.min(64 * 1024));
    let mut bytes = Vec::with_capacity(initial);
    while let Some(chunk) = response.chunk().await.map_err(|error| net::offline(error).to_string())? {
        if bytes.len().saturating_add(chunk.len()) > MAX_JPEG_BYTES {
            return Err("Antwort zu groß".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use tokio::sync::{Barrier, Notify, watch};

    fn fake_jpeg(size: usize, tag: u8) -> Vec<u8> {
        assert!(size >= 5);
        let mut bytes = vec![tag; size];
        bytes[0] = 0xFF;
        bytes[1] = 0xD8;
        bytes[2] = 0xFF;
        bytes[size - 2] = 0xFF;
        bytes[size - 1] = 0xD9;
        bytes
    }

    #[derive(Default)]
    struct MemoryStore {
        files: StdMutex<HashMap<CutoutKey, Vec<u8>>>,
        fail_writes: AtomicBool,
        target_read: Option<(CutoutKey, AtomicUsize, usize, Arc<Notify>)>,
    }

    impl MemoryStore {
        fn insert(&self, key: CutoutKey, bytes: Vec<u8>) {
            lock_std(&self.files).insert(key, bytes);
        }

        fn get_raw(&self, key: CutoutKey) -> Option<Vec<u8>> {
            lock_std(&self.files).get(&key).cloned()
        }
    }

    impl CutoutStore for MemoryStore {
        fn read(&self, key: CutoutKey) -> impl Future<Output = Option<Vec<u8>>> + Send {
            let found = lock_std(&self.files)
                .get(&key)
                .filter(|bytes| is_valid_jpeg(bytes))
                .cloned();
            if let Some((target, counter, at_count, notify)) = &self.target_read
                && *target == key
                && counter.fetch_add(1, Ordering::SeqCst) + 1 == *at_count
            {
                notify.notify_one();
            }
            std::future::ready(found)
        }

        fn write(&self, key: CutoutKey, bytes: Vec<u8>) -> impl Future<Output = Result<(), String>> + Send {
            let result = if self.fail_writes.load(Ordering::Acquire) {
                Err("Speichern fehlgeschlagen".to_owned())
            } else {
                lock_std(&self.files).insert(key, bytes);
                Ok(())
            };
            std::future::ready(result)
        }
    }

    impl Cutouts {
        fn for_test(never_online: bool) -> Cutouts {
            Cutouts {
                folder: PathBuf::new(),
                client: None,
                permits: Semaphore::new(PARALLEL_REQUESTS),
                key_locks: StdMutex::default(),
                paused_until: StdMutex::default(),
                never_online,
                waiter_joined: Notify::new(),
            }
        }

        fn key_locks_len(&self) -> usize {
            lock_std(&self.key_locks).len()
        }
    }

    struct InFlightGuard(Arc<AtomicUsize>);

    impl Drop for InFlightGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn parse_valid_and_invalid_keys() {
        assert_eq!(
            CutoutKey::parse("83.822_-5.391.jpg"),
            Some(CutoutKey { ra_milli: 83_822, dec_milli: -5_391, scope: DEFAULT_SCOPE })
        );
        assert_eq!(CutoutKey::parse("83.8_-5.jpg"), CutoutKey::parse("83.800_-5.000.jpg"));
        assert_eq!(CutoutKey::parse("83.82_-5.3.jpg"), CutoutKey::parse("83.820_-5.300.jpg"));
        assert_eq!(CutoutKey::parse("0_-0.000.jpg"), CutoutKey::parse("0.000_0.000.jpg"));
        assert_eq!(CutoutKey::parse("-0.000_-0.000.jpg"), CutoutKey::parse("0.000_0.000.jpg"));
        assert_eq!(
            CutoutKey::parse("0.005_-0.005.jpg"),
            Some(CutoutKey { ra_milli: 5, dec_milli: -5, scope: DEFAULT_SCOPE })
        );
        assert_eq!(
            CutoutKey::parse("0_90.jpg"),
            Some(CutoutKey { ra_milli: 0, dec_milli: 90_000, scope: DEFAULT_SCOPE })
        );
        assert_eq!(
            CutoutKey::parse("359.999_-90.000.jpg"),
            Some(CutoutKey { ra_milli: 359_999, dec_milli: -90_000, scope: DEFAULT_SCOPE })
        );

        let invalid = [
            "360_0.jpg",
            "360.000_0.jpg",
            "359.9999_0.jpg",
            "-0.001_0.jpg",
            "-1_0.jpg",
            "0_90.001.jpg",
            "0_-90.001.jpg",
            "0_91.jpg",
            "0_-91.jpg",
            "83.8221_-5.391.jpg",
            "83.822_-5.3912.jpg",
            "+83.822_-5.391.jpg",
            "83.822_+5.391.jpg",
            "1e2_5.jpg",
            "83.822_1E1.jpg",
            " 83.822_-5.391.jpg",
            "83.822_-5.391 .jpg",
            "83.822_ -5.391.jpg",
            "83.822 _-5.391.jpg",
            "NaN_0.jpg",
            "0_NaN.jpg",
            "inf_0.jpg",
            "-inf_0.jpg",
            "../x.jpg",
            "../83.822_-5.391.jpg",
            "/83.822_-5.391.jpg",
            "a/83.822_-5.391.jpg",
            r"a\83.822_-5.391.jpg",
            "83.822_-5.391.jpg/",
            "83.822_-5.391.png",
            "83.822_-5.391.JPG",
            "83.822_-5.391",
            "",
            ".jpg",
            "_.jpg",
            "0_.jpg",
            "_0.jpg",
            "83._5.jpg",
            ".8_5.jpg",
            "83..2_5.jpg",
            "83.2.1_5.jpg",
            "83_5_1.jpg",
            "0_--5.jpg",
            "0_-.jpg",
            "83.822_-5.391.jpg?x=1",
            "83.822_-5.391.jpg#top",
            "99999999999999999999_0.jpg",
        ];
        for path in invalid {
            assert_eq!(CutoutKey::parse(path), None, "erwartet None für {path:?}");
        }
    }

    #[test]
    fn urls_match_expected_services_and_coordinates() {
        let orion = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
        assert_eq!(
            orion.url(SERVICE),
            "https://alasky.cds.unistra.fr/hips-image-services/hips2fits?hips=CDS%2FP%2FDSS2%2Fcolor&width=440&height=782&fov=3.925&projection=TAN&coordsys=icrs&ra=83.822&dec=-5.391&format=jpg"
        );
        assert_eq!(
            orion.url(SERVICE_MIRROR),
            "https://alaskybis.cds.unistra.fr/hips-image-services/hips2fits?hips=CDS%2FP%2FDSS2%2Fcolor&width=440&height=782&fov=3.925&projection=TAN&coordsys=icrs&ra=83.822&dec=-5.391&format=jpg"
        );
        assert_eq!(SERVICES, [SERVICE, SERVICE_MIRROR]);
        for service in SERVICES {
            assert!(service.starts_with("https://alasky") && service.ends_with(".cds.unistra.fr/hips-image-services/hips2fits"));
        }

        let small_neg = CutoutKey::parse("0.005_-0.005.jpg").unwrap();
        assert_eq!(
            small_neg.url(SERVICE),
            "https://alasky.cds.unistra.fr/hips-image-services/hips2fits?hips=CDS%2FP%2FDSS2%2Fcolor&width=440&height=782&fov=3.925&projection=TAN&coordsys=icrs&ra=0.005&dec=-0.005&format=jpg"
        );

        let small_pos = CutoutKey::parse("0.005_0.005.jpg").unwrap();
        assert!(small_pos.url(SERVICE_MIRROR).ends_with("&ra=0.005&dec=0.005&format=jpg"));

        let neg_zero = CutoutKey::parse("0_-0.000.jpg").unwrap();
        assert!(neg_zero.url(SERVICE).ends_with("&ra=0.000&dec=0.000&format=jpg"));

        let pole = CutoutKey::parse("359.999_-90.jpg").unwrap();
        assert!(pole.url(SERVICE).ends_with("&ra=359.999&dec=-90.000&format=jpg"));
    }

    #[test]
    fn each_telescope_gets_its_own_field_and_file() {
        let s50 = CutoutKey::parse("s50/83.822_-5.391.jpg").unwrap();
        assert!(s50.url(SERVICE).contains("&width=440&height=782&fov=1.276&"), "{}", s50.url(SERVICE));
        assert_eq!(s50.file_name(), "ziel-v1-s50-83.822_-5.391.jpg");
        let dwarf = CutoutKey::parse("dwarf3/83.822_-5.391.jpg").unwrap();
        assert!(dwarf.url(SERVICE).contains("&width=782&height=440&fov=2.933&"), "{}", dwarf.url(SERVICE));

        let plain = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
        assert_eq!(plain, CutoutKey::parse("s30pro/83.822_-5.391.jpg").unwrap());
        assert_eq!(plain.file_name(), "ziel-v1-83.822_-5.391.jpg");
        assert_ne!(plain, s50);
        for wrong in ["s99/83.822_-5.391.jpg", "/83.822_-5.391.jpg", "s50/s50/83.822_-5.391.jpg", "../83.822_-5.391.jpg"] {
            assert_eq!(CutoutKey::parse(wrong), None, "{wrong}");
        }

        assert!(should_remove("ziel-v0-s50-83.822_-5.391.jpg"));
        assert!(should_remove("ziel-v1-dwarf3-83.822_-5.391.jpg.teil2"));
        assert!(!should_remove("ziel-v1-s50-83.822_-5.391.jpg"));
        assert!(!should_remove("ziel-v0-s99-83.822_-5.391.jpg"));
    }

    #[test]
    fn file_names_and_cleanup_rules() {
        let orion = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
        let small = CutoutKey::parse("0.005_-0.005.jpg").unwrap();
        let zero = CutoutKey::parse("0_-0.000.jpg").unwrap();
        let zero_canon = CutoutKey::parse("0.000_0.000.jpg").unwrap();

        let names = [orion.file_name(), small.file_name(), zero.file_name()];
        for name in &names {
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')),
                "unerlaubtes Zeichen in {name}"
            );
        }
        assert_ne!(orion.file_name(), small.file_name());
        assert_ne!(small.file_name(), zero.file_name());
        assert_eq!(zero.file_name(), zero_canon.file_name());

        let partial = format!("{}.teil0", orion.file_name());
        for removable in [
            "ziel-v0-83.822_-5.391.jpg",
            "ziel-v2-83.822_-5.391.jpg",
            "ziel-v0-0.005_-0.005.jpg.teil3",
            "ziel-v1-0.005_-0.005.jpg.teil42",
            partial.as_str(),
        ] {
            assert!(should_remove(removable), "{removable} sollte entfernt werden");
        }
        assert!(should_remove_for_style(&orion.file_name(), STYLE + 1));

        for kept in [
            orion.file_name().as_str(),
            small.file_name().as_str(),
            "notizen.txt",
            "83.822_-5.391.jpg",
            "index.db",
            "ziel-v1-83.822_-5.391.png",
            "ziel-v0-fremd.jpg",
            "ziel-v01-83.822_-5.391.jpg",
            "ziel-v1-83.822_-5.391.jpg.teil",
            "ziel-v1-83.822_-5.391.jpg.teil0.bak",
            "alt",
            "unterordner",
            "ziel-v0",
            "ziel-v1",
        ] {
            assert!(!should_remove(kept), "{kept} muss bleiben");
        }
    }

    #[test]
    fn jpeg_validation_checks_bounds_and_markers() {
        assert!(is_valid_jpeg(&fake_jpeg(MIN_JPEG_BYTES, 0x11)));
        assert!(is_valid_jpeg(&fake_jpeg(30_000, 0x22)));
        assert!(is_valid_jpeg(&fake_jpeg(MAX_JPEG_BYTES, 0x33)));

        // Zu klein oder zu groß.
        assert!(!is_valid_jpeg(&[]));
        assert!(!is_valid_jpeg(&[0xFF, 0xD8, 0xFF, 0xD9]));
        assert!(!is_valid_jpeg(&fake_jpeg(MIN_JPEG_BYTES - 1, 0x11)));
        assert!(!is_valid_jpeg(&fake_jpeg(MAX_JPEG_BYTES + 1, 0x11)));

        // Falscher Anfang.
        let mut bad_start = fake_jpeg(4_096, 0x11);
        bad_start[0] = 0x00;
        assert!(!is_valid_jpeg(&bad_start));
        let mut bad_marker = fake_jpeg(4_096, 0x11);
        bad_marker[2] = 0xE0;
        assert!(!is_valid_jpeg(&bad_marker));

        // Falsches Ende.
        let mut bad_end = fake_jpeg(4_096, 0x11);
        let last = bad_end.len() - 1;
        bad_end[last] = 0xD8;
        assert!(!is_valid_jpeg(&bad_end));

        // HTML (kurz und in gültiger Dateigröße).
        assert!(!is_valid_jpeg(b"<html><body>503 Service Unavailable</body></html>"));
        let mut big_html = b"<html><body>".to_vec();
        big_html.resize(4_096, b' ');
        big_html.extend_from_slice(b"</body></html>");
        assert!(!is_valid_jpeg(&big_html));
    }

    #[test]
    fn workflow_primary_mirror_fallback_and_corrupted_reload() {
        tauri::async_runtime::block_on(async {
            let cutouts = Cutouts::for_test(false);
            let store = MemoryStore::default();
            let t0 = Instant::now();

            // Erster Dienst liefert gültiges JPEG -> wird gespeichert, zweiter Aufruf ohne Netz.
            let k1 = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
            let img1 = fake_jpeg(3_000, 0x11);
            let seen_urls = StdMutex::new(Vec::new());
            let loaded = cutouts
                .load_image(k1, || t0, &store, |url| {
                    lock_std(&seen_urls).push(url);
                    let body = img1.clone();
                    async move { Ok(body) }
                })
                .await;
            assert_eq!(loaded.as_deref(), Some(img1.as_slice()));
            assert_eq!(lock_std(&seen_urls).as_slice(), [k1.url(SERVICE)].as_slice());
            assert_eq!(store.get_raw(k1).as_deref(), Some(img1.as_slice()));

            let cached = cutouts
                .load_image(k1, || t0, &store, |_| async { Err("darf nicht ins Netz".to_owned()) })
                .await;
            assert_eq!(cached.as_deref(), Some(img1.as_slice()));

            // Erster Dienst gibt Fehler, zweiter liefert gültiges JPEG.
            let k2 = CutoutKey::parse("10.684_41.269.jpg").unwrap();
            let img2 = fake_jpeg(3_200, 0x22);
            let urls2 = StdMutex::new(Vec::new());
            let loaded2 = cutouts
                .load_image(k2, || t0, &store, |url| {
                    lock_std(&urls2).push(url.clone());
                    let body = img2.clone();
                    async move {
                        if url.starts_with(SERVICE) {
                            Err("Fehler 503".to_owned())
                        } else {
                            Ok(body)
                        }
                    }
                })
                .await;
            assert_eq!(loaded2.as_deref(), Some(img2.as_slice()));
            assert_eq!(lock_std(&urls2).as_slice(), [k2.url(SERVICE), k2.url(SERVICE_MIRROR)].as_slice());
            assert_eq!(store.get_raw(k2).as_deref(), Some(img2.as_slice()));

            // Erster Dienst liefert kaputte Daten (HTML), zweiter liefert gültiges JPEG.
            let k3 = CutoutKey::parse("202.470_47.195.jpg").unwrap();
            let img3 = fake_jpeg(3_400, 0x33);
            let urls3 = StdMutex::new(Vec::new());
            let loaded3 = cutouts
                .load_image(k3, || t0, &store, |url| {
                    lock_std(&urls3).push(url.clone());
                    let body = img3.clone();
                    async move {
                        if url.starts_with(SERVICE) {
                            Ok(b"<html>Wartung</html>".to_vec())
                        } else {
                            Ok(body)
                        }
                    }
                })
                .await;
            assert_eq!(loaded3.as_deref(), Some(img3.as_slice()));
            assert_eq!(lock_std(&urls3).as_slice(), [k3.url(SERVICE), k3.url(SERVICE_MIRROR)].as_slice());

            // Kaputte gespeicherte Datei wird neu geladen und ersetzt.
            let k4 = CutoutKey::parse("314.680_44.330.jpg").unwrap();
            store.insert(k4, b"abgeschnitten".to_vec());
            let img4 = fake_jpeg(3_600, 0x44);
            let loaded4 = cutouts
                .load_image(k4, || t0, &store, |_| {
                    let body = img4.clone();
                    async move { Ok(body) }
                })
                .await;
            assert_eq!(loaded4.as_deref(), Some(img4.as_slice()));
            assert_eq!(store.get_raw(k4).as_deref(), Some(img4.as_slice()));

            // Schreibfehler: Bild wird trotzdem geliefert.
            let k5 = CutoutKey::parse("12.000_-25.000.jpg").unwrap();
            let img5 = fake_jpeg(3_800, 0x55);
            store.fail_writes.store(true, Ordering::Release);
            let loaded5 = cutouts
                .load_image(k5, || t0, &store, |_| {
                    let body = img5.clone();
                    async move { Ok(body) }
                })
                .await;
            assert_eq!(loaded5.as_deref(), Some(img5.as_slice()));
            assert!(store.get_raw(k5).is_none());
            assert_eq!(cutouts.key_locks_len(), 0);
        });
    }

    #[test]
    fn workflow_pauses_after_both_fail_and_recovers_after_pause() {
        tauri::async_runtime::block_on(async {
            let cutouts = Cutouts::for_test(false);
            let store = MemoryStore::default();
            let t0 = Instant::now();

            let cached_key = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
            let cached_img = fake_jpeg(3_000, 0x10);
            store.insert(cached_key, cached_img.clone());

            let failing_key = CutoutKey::parse("10.000_20.000.jpg").unwrap();
            let calls = AtomicUsize::new(0);
            let first = cutouts
                .load_image(failing_key, || t0, &store, |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async { Err("keine Verbindung".to_owned()) }
                })
                .await;
            assert!(first.is_none());
            assert_eq!(calls.load(Ordering::SeqCst), 2);

            // Während der 30-Sekunden-Pause kein weiterer Aufruf für Fehlendes.
            let other_key = CutoutKey::parse("30.000_40.000.jpg").unwrap();
            for offset in [0, 10, 29] {
                let now = t0 + Duration::from_secs(offset);
                let result = cutouts
                    .load_image(other_key, || now, &store, |_| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        async { Ok(fake_jpeg(3_000, 0x99)) }
                    })
                    .await;
                assert!(result.is_none(), "bei +{offset} s muss Pause greifen");
            }
            assert_eq!(calls.load(Ordering::SeqCst), 2);

            // Bereits gespeichertes Bild kommt auch während der Pause ohne Netz.
            let during_pause = cutouts
                .load_image(cached_key, || t0 + Duration::from_secs(15), &store, |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async { Err("darf nicht ins Netz".to_owned()) }
                })
                .await;
            assert_eq!(during_pause.as_deref(), Some(cached_img.as_slice()));
            assert_eq!(calls.load(Ordering::SeqCst), 2);

            // Nach 30 Sekunden wird wieder geladen.
            let recovered_img = fake_jpeg(3_100, 0x20);
            let recovered = cutouts
                .load_image(other_key, || t0 + PAUSE, &store, |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    let body = recovered_img.clone();
                    async move { Ok(body) }
                })
                .await;
            assert_eq!(recovered.as_deref(), Some(recovered_img.as_slice()));
            assert_eq!(calls.load(Ordering::SeqCst), 3);
            assert_eq!(cutouts.key_locks_len(), 0);
        });
    }

    #[test]
    fn workflow_deduplicates_concurrent_requests_for_same_key() {
        tauri::async_runtime::block_on(async {
            let cutouts = Arc::new(Cutouts::for_test(false));
            let store = Arc::new(MemoryStore::default());
            let key = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
            let img = fake_jpeg(3_000, 0x30);
            let t0 = Instant::now();

            let calls = Arc::new(AtomicUsize::new(0));
            let entered = Arc::new(Notify::new());
            let (release_tx, release_rx) = watch::channel(false);

            let task1 = {
                let cutouts = Arc::clone(&cutouts);
                let store = Arc::clone(&store);
                let calls = Arc::clone(&calls);
                let entered = Arc::clone(&entered);
                let img = img.clone();
                let rx_base = release_rx.clone();
                tauri::async_runtime::spawn(async move {
                    cutouts
                        .load_image(key, move || t0, store.as_ref(), move |_| {
                            let calls = Arc::clone(&calls);
                            let entered = Arc::clone(&entered);
                            let img = img.clone();
                            let mut rx = rx_base.clone();
                            async move {
                                calls.fetch_add(1, Ordering::SeqCst);
                                entered.notify_one();
                                let _ = rx.wait_for(|&go| go).await;
                                Ok(img)
                            }
                        })
                        .await
                })
            };

            entered.notified().await;

            let task2 = {
                let cutouts = Arc::clone(&cutouts);
                let store = Arc::clone(&store);
                let calls = Arc::clone(&calls);
                let img = img.clone();
                tauri::async_runtime::spawn(async move {
                    cutouts
                        .load_image(key, move || t0, store.as_ref(), move |_| {
                            let calls = Arc::clone(&calls);
                            let img = img.clone();
                            async move {
                                calls.fetch_add(1, Ordering::SeqCst);
                                Ok(img)
                            }
                        })
                        .await
                })
            };

            cutouts.waiter_joined.notified().await;
            let _ = release_tx.send(true);

            let first = task1.await.unwrap();
            let second = task2.await.unwrap();
            assert_eq!(first.as_deref(), Some(img.as_slice()));
            assert_eq!(second.as_deref(), Some(img.as_slice()));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert_eq!(cutouts.key_locks_len(), 0);
        });
    }

    #[test]
    fn workflow_limits_parallel_downloads_to_two() {
        tauri::async_runtime::block_on(async {
            let k1 = CutoutKey::parse("10.000_10.000.jpg").unwrap();
            let k2 = CutoutKey::parse("20.000_20.000.jpg").unwrap();
            let k3 = CutoutKey::parse("30.000_30.000.jpg").unwrap();
            let t0 = Instant::now();

            let k3_at_semaphore = Arc::new(Notify::new());
            let cutouts = Arc::new(Cutouts::for_test(false));
            let store = Arc::new(MemoryStore {
                files: StdMutex::default(),
                fail_writes: AtomicBool::new(false),
                target_read: Some((k3, AtomicUsize::new(0), 2, Arc::clone(&k3_at_semaphore))),
            });

            let in_flight = Arc::new(AtomicUsize::new(0));
            let max_in_flight = Arc::new(AtomicUsize::new(0));
            let total_calls = Arc::new(AtomicUsize::new(0));
            let two_active = Arc::new(Barrier::new(2));
            let two_reached = Arc::new(Notify::new());
            let (release_tx, release_rx) = watch::channel(false);

            let spawn_one = |key: CutoutKey, tag: u8| {
                let cutouts = Arc::clone(&cutouts);
                let store = Arc::clone(&store);
                let in_flight = Arc::clone(&in_flight);
                let max_in_flight = Arc::clone(&max_in_flight);
                let total_calls = Arc::clone(&total_calls);
                let two_active = Arc::clone(&two_active);
                let two_reached = Arc::clone(&two_reached);
                let rx_base = release_rx.clone();
                tauri::async_runtime::spawn(async move {
                    cutouts
                        .load_image(key, move || t0, store.as_ref(), move |_| {
                            let in_flight = Arc::clone(&in_flight);
                            let max_in_flight = Arc::clone(&max_in_flight);
                            let total_calls = Arc::clone(&total_calls);
                            let two_active = Arc::clone(&two_active);
                            let two_reached = Arc::clone(&two_reached);
                            let mut rx = rx_base.clone();
                            async move {
                                let current = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                                let _guard = InFlightGuard(Arc::clone(&in_flight));
                                max_in_flight.fetch_max(current, Ordering::SeqCst);
                                let idx = total_calls.fetch_add(1, Ordering::SeqCst);
                                if idx < 2 {
                                    if two_active.wait().await.is_leader() {
                                        two_reached.notify_one();
                                    }
                                    let _ = rx.wait_for(|&go| go).await;
                                }
                                Ok(fake_jpeg(3_000, tag))
                            }
                        })
                        .await
                })
            };

            let task1 = spawn_one(k1, 0x41);
            let task2 = spawn_one(k2, 0x42);
            two_reached.notified().await;

            let task3 = spawn_one(k3, 0x43);
            k3_at_semaphore.notified().await;

            assert_eq!(in_flight.load(Ordering::SeqCst), 2);
            assert_eq!(total_calls.load(Ordering::SeqCst), 2);
            assert_eq!(cutouts.permits.available_permits(), 0);

            let _ = release_tx.send(true);

            assert_eq!(task1.await.unwrap().as_deref(), Some(fake_jpeg(3_000, 0x41).as_slice()));
            assert_eq!(task2.await.unwrap().as_deref(), Some(fake_jpeg(3_000, 0x42).as_slice()));
            assert_eq!(task3.await.unwrap().as_deref(), Some(fake_jpeg(3_000, 0x43).as_slice()));
            assert_eq!(total_calls.load(Ordering::SeqCst), 3);
            assert_eq!(max_in_flight.load(Ordering::SeqCst), 2);
            assert_eq!(in_flight.load(Ordering::SeqCst), 0);
            assert_eq!(cutouts.key_locks_len(), 0);
        });
    }

    #[test]
    fn workflow_offline_never_fetches() {
        tauri::async_runtime::block_on(async {
            let cutouts = Cutouts::for_test(true);
            let store = MemoryStore::default();
            let t0 = Instant::now();

            let cached_key = CutoutKey::parse("83.822_-5.391.jpg").unwrap();
            let cached_img = fake_jpeg(3_000, 0x77);
            store.insert(cached_key, cached_img.clone());

            let missing_key = CutoutKey::parse("15.000_-15.000.jpg").unwrap();
            let calls = AtomicUsize::new(0);

            let from_cache = cutouts
                .load_image(cached_key, || t0, &store, |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async { Ok(fake_jpeg(3_000, 0x88)) }
                })
                .await;
            assert_eq!(from_cache.as_deref(), Some(cached_img.as_slice()));

            let missing = cutouts
                .load_image(missing_key, || t0, &store, |_| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    async { Ok(fake_jpeg(3_000, 0x88)) }
                })
                .await;
            assert!(missing.is_none());
            assert_eq!(calls.load(Ordering::SeqCst), 0);
            assert_eq!(cutouts.key_locks_len(), 0);
        });
    }
}
