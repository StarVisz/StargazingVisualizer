//! Dateisystem im Speicher mit eingespielten Fehlern, für Tests. Verhält sich wie [`crate::win::WinFs`] unter
//! Windows: Groß- und Kleinschreibung zählt nicht, nichts wird überschrieben, Laufwerke haben Kennung, Buchstaben,
//! Kapazität und Papierkorb.
//!
//! Jeder Aufruf einer Methode von [`Fs`] außer `mount_of` zählt als eine Operation, ab 1 gezählt ([`FakeFs::ops`]).
//! Fehler werden über diese Nummer eingespielt. So lässt sich ein Auftrag vor und nach *jeder* einzelnen Operation
//! abbrechen. Nach einem simulierten Absturz liefert jede weitere Operation `Crashed`, bis [`FakeFs::clear_faults`]
//! den „Neustart“ markiert. Der Inhalt bleibt dabei erhalten wie auf einer echten Platte.
//!
//! Die Zeit läuft als Zähler: Jede verändernde Operation erhöht ihn, neue Stempel bekommen den aktuellen Wert.
//! `modified` einer Kopie ist der der Quelle, `changed` und `file_id` sind neu. Umbenennen behält die Datei-ID.

use crate::fs::{
    DirEntry, EntryKind, FileStamp, Fs, FsError, FsErrorKind, Hash, RecycleBin, RecycleOutcome, Tick,
};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const DEFAULT_RECYCLE_MAX: u64 = 10 << 30;
const CHUNK_BYTES: usize = 64 * 1024;

/// Eingespielter Fehler. `op` ist die Nummer der Operation, ab 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Absturz vor Operation `op`: Sie passiert nicht, sie und alle folgenden liefern `Crashed`.
    CrashBefore(u64),
    /// Operation `op` passiert vollständig, ihr Ergebnis erreicht den Aufrufer aber nicht (`Crashed`), danach wie oben.
    CrashAfter(u64),
    /// Operation `op` muss `copy_new` oder `write_new` sein: Es wird nur die erste Hälfte geschrieben, dann `Crashed`.
    CrashMidWrite(u64),
    /// Das Laufwerk wird vor Operation `op` abgezogen (wie [`FakeFs::unplug`]).
    UnplugBefore(u64, String),
    /// Operation `op` schlägt mit `Other` fehl („Lesefehler“), ohne etwas zu ändern.
    IoError(u64),
    /// Operation `op` muss `copy_new` sein: Am Ziel kippt ein Bit in der Mitte. Die zurückgegebene Prüfsumme ist die
    /// der echten Quelle, so wie eine Platte, die beim Schreiben still Daten verdirbt.
    CorruptWrite(u64),
    /// Vor Operation `op` ändert ein anderes Programm die Datei: Inhalt (letztes Byte gekippt), `modified` und
    /// `changed` neu.
    ModifyBefore(u64, PathBuf),
    /// Vor Operation `op` ändert ein anderes Programm nur Metadaten: `changed` neu, Inhalt und `modified` bleiben.
    TouchBefore(u64, PathBuf),
    /// Ab Operation `op` hält ein anderes Programm die Datei offen: `remove_file`, `recycle`, `copy_new`,
    /// `hash_uncached` und `rename_new` (als Quelle) liefern `InUse`.
    LockBefore(u64, PathBuf),
    /// Vor Operation `op` löscht ein anderes Programm die Datei.
    RemoveBefore(u64, PathBuf),
    /// Vor Operation `op` legt ein anderes Programm eine Datei an (Inhalt wie übergeben).
    CreateBefore(u64, PathBuf, Vec<u8>),
    /// Ab jetzt löscht der Papierkorb endgültig (`recycle` liefert `Destroyed`).
    RecycleDestroys,
}

/// Lesende Sicht für die Prüfung nach jeder verändernden Operation.
pub struct FakeView<'a> {
    state: &'a FakeState,
}

impl FakeView<'_> {
    /// Inhalt einer Datei, `None`, wenn sie fehlt oder ihr Laufwerk abgezogen ist.
    pub fn content(&self, path: &Path) -> Option<&[u8]> {
        let parsed = parse_path(path).ok()?;
        if parsed.lower.is_empty() {
            return None;
        }
        let vol = self.state.volume_by_mount(parsed.drive)?;
        match vol.entries.get(&parsed.lower) {
            Some(FakeEntry::File(file)) => Some(file.data.as_slice()),
            _ => None,
        }
    }
}

type Invariant = Box<dyn Fn(&FakeView<'_>) -> Result<(), String> + Send + Sync>;

/// Dateisystem im Speicher. Thread-sicher über eine Mutex.
pub struct FakeFs {
    state: Mutex<FakeState>,
}

struct FakeFile {
    original_name: String,
    data: Vec<u8>,
    modified: i64,
    changed: i64,
    file_id: u128,
    /// Auf einem exFAT-Laufwerk: Windows kennt dort keine `ChangeTime` und liefert 0.
    exfat: bool,
}

impl FakeFile {
    fn stamp(&self) -> FileStamp {
        FileStamp {
            size: self.data.len() as u64,
            modified: self.modified,
            changed: if self.exfat { 0 } else { self.changed },
            file_id: self.file_id,
        }
    }
}

enum FakeEntry {
    File(FakeFile),
    Dir { original_name: String },
    Other { original_name: String },
}

impl FakeEntry {
    fn original_name(&self) -> &str {
        match self {
            FakeEntry::File(file) => &file.original_name,
            FakeEntry::Dir { original_name } | FakeEntry::Other { original_name } => original_name,
        }
    }

    fn kind(&self) -> EntryKind {
        match self {
            FakeEntry::File(file) => EntryKind::File(file.stamp()),
            FakeEntry::Dir { .. } => EntryKind::Dir,
            FakeEntry::Other { .. } => EntryKind::Other,
        }
    }
}

struct RecycledEntry {
    seq: u64,
    original_path: PathBuf,
    data: Vec<u8>,
}

struct VolumeState {
    id: String,
    mount: Option<char>,
    last_mount: char,
    capacity: u64,
    entries: BTreeMap<Vec<String>, FakeEntry>,
    recycle_max_bytes: u64,
    /// Vorab eingestellte Papierkorb-Belegung ohne einzelne Einträge in `recycle_items`.
    recycle_base_used: u64,
    recycle_nuke_on_delete: bool,
    recycle_items: VecDeque<RecycledEntry>,
}

impl VolumeState {
    fn used_bytes(&self) -> u64 {
        let mut total = 0u64;
        for entry in self.entries.values() {
            if let FakeEntry::File(file) = entry {
                total = total.saturating_add(file.data.len() as u64);
            }
        }
        total
    }

    fn free_bytes(&self) -> u64 {
        self.capacity.saturating_sub(self.used_bytes())
    }

    fn recycle_items_bytes(&self) -> u64 {
        let mut total = 0u64;
        for item in &self.recycle_items {
            total = total.saturating_add(item.data.len() as u64);
        }
        total
    }

    fn recycle_used_bytes(&self) -> u64 {
        self.recycle_base_used.saturating_add(self.recycle_items_bytes())
    }

    fn display_path(&self, mount: char, key: &[String]) -> PathBuf {
        let mut text = format!("{mount}:\\");
        for (i, segment) in key.iter().enumerate() {
            if i > 0 {
                text.push('\\');
            }
            if let Some(entry) = self.entries.get(&key[..=i]) {
                text.push_str(entry.original_name());
            } else {
                text.push_str(segment);
            }
        }
        PathBuf::from(text)
    }

    fn parent_is_dir(&self, key: &[String]) -> bool {
        if key.len() <= 1 {
            return true;
        }
        matches!(self.entries.get(&key[..key.len() - 1]), Some(FakeEntry::Dir { .. }))
    }

    fn ensure_parent_dirs(&mut self, lower: &[String], orig: &[String]) {
        for (i, orig_name) in orig.iter().take(lower.len().saturating_sub(1)).enumerate() {
            let prefix = lower[..=i].to_vec();
            if !matches!(self.entries.get(&prefix), Some(FakeEntry::Dir { .. })) {
                self.entries.insert(prefix, FakeEntry::Dir { original_name: orig_name.clone() });
            }
        }
    }

    fn has_children(&self, dir_key: &[String]) -> bool {
        self.entries
            .keys()
            .any(|key| key.len() > dir_key.len() && key[..dir_key.len()] == *dir_key)
    }
}

struct ParsedPath {
    drive: char,
    lower: Vec<String>,
    orig: Vec<String>,
}

impl ParsedPath {
    fn leaf_orig(&self) -> String {
        self.orig.last().cloned().unwrap_or_default()
    }
}

fn parse_mount(mount: &str) -> char {
    let bytes = mount.as_bytes();
    let valid = (bytes.len() == 2
        || (bytes.len() == 3 && matches!(bytes[2], b'\\' | b'/')))
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':';
    assert!(valid, "Ungültiger Laufwerksbuchstabe für FakeFs: '{mount}'");
    bytes[0].to_ascii_uppercase() as char
}

fn parse_path(path: &Path) -> Result<ParsedPath, FsError> {
    let raw = path.to_str().ok_or_else(|| {
        FsError::new(FsErrorKind::Other, path, format!("{}: Pfad ist kein gültiges UTF-8", path.display()))
    })?;
    let bytes = raw.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
    {
        return Err(FsError::new(
            FsErrorKind::Other,
            path,
            format!("{}: relativer oder ungültiger Pfad", path.display()),
        ));
    }
    let drive = bytes[0].to_ascii_uppercase() as char;
    let rest = &raw[3..];
    if rest.is_empty() {
        return Ok(ParsedPath { drive, lower: Vec::new(), orig: Vec::new() });
    }
    // Ein einzelner abschließender Trenner bei Ordnerpfaden wie `E:\a\` bleibt erlaubt, doppelte Trenner nicht.
    let trimmed = if rest.len() > 1 {
        rest.strip_suffix(['\\', '/']).unwrap_or(rest)
    } else {
        rest
    };
    let mut lower = Vec::new();
    let mut orig = Vec::new();
    for part in trimmed.split(['\\', '/']) {
        if part.is_empty() || part == "." || part == ".." {
            return Err(FsError::new(
                FsErrorKind::Other,
                path,
                format!("{}: ungültiger Pfadbestandteil", path.display()),
            ));
        }
        lower.push(part.to_lowercase());
        orig.push(part.to_owned());
    }
    Ok(ParsedPath { drive, lower, orig })
}

struct FakeState {
    volumes: Vec<VolumeState>,
    clock: i64,
    next_file_id: u128,
    next_recycle_seq: u64,
    op_names: Vec<&'static str>,
    op_paths: Vec<PathBuf>,
    faults: Vec<Fault>,
    locked: Vec<(String, Vec<String>)>,
    crashed: bool,
    invariant: Option<Invariant>,
    violations: Vec<String>,
    /// Pfadpaare, die wie über eine Verknüpfung dieselbe Datei meinen (klein geschrieben, `\`).
    same_pairs: Vec<(String, String)>,
    /// Abgezogene Laufwerke sehen aus wie leere ([`FakeFs::set_unplugged_looks_missing`]).
    looks_missing: bool,
}

impl FakeState {
    fn new() -> FakeState {
        FakeState {
            volumes: Vec::new(),
            clock: 1_000_000,
            next_file_id: 1,
            next_recycle_seq: 1,
            op_names: Vec::new(),
            op_paths: Vec::new(),
            faults: Vec::new(),
            locked: Vec::new(),
            crashed: false,
            invariant: None,
            violations: Vec::new(),
            same_pairs: Vec::new(),
            looks_missing: false,
        }
    }

    /// Gibt es unter dem Pfad einen Eintrag (Datei oder Ordner)? Für `same_file`.
    fn entry_exists(&self, path: &Path) -> Result<Option<(String, Vec<String>)>, FsError> {
        let parsed = parse_path(path)?;
        let idx = self.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
        let volume = &self.volumes[idx];
        if parsed.lower.is_empty() || volume.entries.contains_key(&parsed.lower) {
            Ok(Some((volume.id.clone(), parsed.lower)))
        } else {
            Ok(None)
        }
    }

    fn next_time(&mut self) -> i64 {
        self.clock += 1;
        self.clock
    }

    fn next_id(&mut self) -> u128 {
        let id = self.next_file_id;
        self.next_file_id += 1;
        id
    }

    fn next_recycle_seq(&mut self) -> u64 {
        let seq = self.next_recycle_seq;
        self.next_recycle_seq += 1;
        seq
    }

    fn volume_by_id(&self, volume: &str) -> Option<&VolumeState> {
        self.volumes.iter().find(|v| v.id == volume)
    }

    fn volume_by_id_mut(&mut self, volume: &str) -> Option<&mut VolumeState> {
        self.volumes.iter_mut().find(|v| v.id == volume)
    }

    fn volume_index_by_mount(&self, drive: char) -> Option<usize> {
        self.volumes.iter().position(|v| v.mount == Some(drive))
    }

    fn volume_by_mount(&self, drive: char) -> Option<&VolumeState> {
        self.volumes.iter().find(|v| v.mount == Some(drive))
    }

    fn volume_by_mount_or_last(&self, drive: char) -> Option<&VolumeState> {
        self.volume_by_mount(drive)
            .or_else(|| self.volumes.iter().find(|v| v.mount.is_none() && v.last_mount == drive))
    }

    fn volume_index_by_mount_or_last(&self, drive: char) -> Option<usize> {
        self.volume_index_by_mount(drive)
            .or_else(|| self.volumes.iter().position(|v| v.mount.is_none() && v.last_mount == drive))
    }

    fn is_locked(&self, vol_id: &str, key: &[String]) -> bool {
        self.locked.iter().any(|(vid, locked_key)| vid == vol_id && locked_key.as_slice() == key)
    }

    fn has_crash_after(&self, op_num: u64) -> bool {
        self.faults.iter().any(|f| matches!(f, Fault::CrashAfter(n) if *n == op_num))
    }

    fn has_crash_mid_write(&self, op_num: u64) -> bool {
        self.faults.iter().any(|f| matches!(f, Fault::CrashMidWrite(n) if *n == op_num))
    }

    fn has_corrupt_write(&self, op_num: u64) -> bool {
        self.faults.iter().any(|f| matches!(f, Fault::CorruptWrite(n) if *n == op_num))
    }

    fn has_recycle_destroys(&self) -> bool {
        self.faults.iter().any(|f| matches!(f, Fault::RecycleDestroys))
    }

    fn check_invariant(&mut self, op_num: u64) {
        let failure = if let Some(check) = self.invariant.as_ref() {
            let view = FakeView { state: self };
            check(&view).err()
        } else {
            None
        };
        if let Some(msg) = failure {
            self.violations.push(format!("Operation {op_num}: {msg}"));
        }
    }

    fn begin_op(&mut self, op_name: &'static str, op_path: &Path) -> Result<u64, FsError> {
        let op_num = self.op_names.len() as u64 + 1;
        self.op_names.push(op_name);
        self.op_paths.push(op_path.to_path_buf());

        if self.crashed {
            return Err(FsError::new(FsErrorKind::Crashed, op_path, "Simulierter Absturz"));
        }

        let before_faults: Vec<Fault> = self
            .faults
            .iter()
            .filter(|f| match f {
                Fault::UnplugBefore(n, _)
                | Fault::ModifyBefore(n, _)
                | Fault::TouchBefore(n, _)
                | Fault::LockBefore(n, _)
                | Fault::RemoveBefore(n, _)
                | Fault::CreateBefore(n, _, _) => *n == op_num,
                _ => false,
            })
            .cloned()
            .collect();

        for fault in before_faults {
            match fault {
                Fault::UnplugBefore(_, volume) => {
                    if let Some(vol) = self.volume_by_id_mut(&volume) {
                        vol.mount = None;
                    }
                }
                Fault::ModifyBefore(_, path) => {
                    if let Ok(parsed) = parse_path(&path)
                        && !parsed.lower.is_empty()
                        && let Some(idx) = self.volume_index_by_mount(parsed.drive)
                    {
                        let now = self.next_time();
                        let changed = if let Some(FakeEntry::File(file)) =
                            self.volumes[idx].entries.get_mut(&parsed.lower)
                        {
                            if let Some(last) = file.data.last_mut() {
                                *last ^= 0xff;
                            } else {
                                file.data.push(0xff);
                            }
                            file.modified = now;
                            file.changed = now;
                            true
                        } else {
                            false
                        };
                        if changed {
                            self.check_invariant(op_num);
                        }
                    }
                }
                Fault::TouchBefore(_, path) => {
                    if let Ok(parsed) = parse_path(&path)
                        && !parsed.lower.is_empty()
                        && let Some(idx) = self.volume_index_by_mount(parsed.drive)
                    {
                        let now = self.next_time();
                        let changed = if let Some(FakeEntry::File(file)) =
                            self.volumes[idx].entries.get_mut(&parsed.lower)
                        {
                            file.changed = now;
                            true
                        } else {
                            false
                        };
                        if changed {
                            self.check_invariant(op_num);
                        }
                    }
                }
                Fault::LockBefore(_, path) => {
                    if let Ok(parsed) = parse_path(&path)
                        && !parsed.lower.is_empty()
                        && let Some(vol) = self.volume_by_mount_or_last(parsed.drive)
                    {
                        let entry = (vol.id.clone(), parsed.lower);
                        if !self.locked.contains(&entry) {
                            self.locked.push(entry);
                        }
                    }
                }
                Fault::RemoveBefore(_, path) => {
                    if let Ok(parsed) = parse_path(&path)
                        && !parsed.lower.is_empty()
                        && let Some(idx) = self.volume_index_by_mount(parsed.drive)
                    {
                        let is_file =
                            matches!(self.volumes[idx].entries.get(&parsed.lower), Some(FakeEntry::File(_)));
                        if is_file {
                            self.volumes[idx].entries.remove(&parsed.lower);
                            self.next_time();
                            self.check_invariant(op_num);
                        }
                    }
                }
                Fault::CreateBefore(_, path, data) => {
                    if let Ok(parsed) = parse_path(&path)
                        && !parsed.lower.is_empty()
                        && let Some(idx) = self.volume_index_by_mount(parsed.drive)
                    {
                        let now = self.next_time();
                        let file_id = self.next_id();
                        let original_name = parsed.leaf_orig();
                        let vol = &mut self.volumes[idx];
                        vol.ensure_parent_dirs(&parsed.lower, &parsed.orig);
                        vol.entries.insert(
                            parsed.lower,
                            FakeEntry::File(FakeFile {
                                original_name,
                                data,
                                modified: now,
                                changed: now,
                                file_id,
                                exfat: false,
                            }),
                        );
                        self.check_invariant(op_num);
                    }
                }
                _ => {}
            }
        }

        if self.faults.iter().any(|f| matches!(f, Fault::CrashBefore(n) if *n == op_num)) {
            self.crashed = true;
            return Err(FsError::new(
                FsErrorKind::Crashed,
                op_path,
                format!("Simulierter Absturz vor Operation {op_num}"),
            ));
        }

        if self.faults.iter().any(|f| matches!(f, Fault::IoError(n) if *n == op_num)) {
            return Err(FsError::new(
                FsErrorKind::Other,
                op_path,
                format!("{}: simulierter Lesefehler", op_path.display()),
            ));
        }

        Ok(op_num)
    }

    fn finish_op<T>(
        &mut self,
        op_num: u64,
        op_path: &Path,
        mutated: bool,
        result: Result<T, FsError>,
    ) -> Result<T, FsError> {
        if mutated {
            self.check_invariant(op_num);
        }
        if self.has_crash_after(op_num) {
            self.crashed = true;
            return Err(FsError::new(
                FsErrorKind::Crashed,
                op_path,
                format!("Simulierter Absturz nach Operation {op_num}"),
            ));
        }
        result
    }
}

impl Default for FakeFs {
    fn default() -> Self {
        FakeFs::new()
    }
}

impl FakeFs {
    pub fn new() -> FakeFs {
        FakeFs { state: Mutex::new(FakeState::new()) }
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Neues Laufwerk mit Kennung `volume` (z. B. `\\?\Volume{aaaa}\`), eingehängt unter `mount` (`"E:"`),
    /// Kapazität in Bytes. Der Wurzelordner existiert. Papierkorb: 10 GiB, leer, eingeschaltet.
    pub fn add_volume(&self, volume: &str, mount: &str, capacity: u64) {
        let drive = parse_mount(mount);
        let mut state = self.lock();
        for existing in &mut state.volumes {
            if existing.mount == Some(drive) {
                existing.mount = None;
            }
        }
        if let Some(existing) = state.volume_by_id_mut(volume) {
            existing.mount = Some(drive);
            existing.last_mount = drive;
            existing.capacity = capacity;
        } else {
            state.volumes.push(VolumeState {
                id: volume.to_owned(),
                mount: Some(drive),
                last_mount: drive,
                capacity,
                entries: BTreeMap::new(),
                recycle_max_bytes: DEFAULT_RECYCLE_MAX,
                recycle_base_used: 0,
                recycle_nuke_on_delete: false,
                recycle_items: VecDeque::new(),
            });
        }
    }

    pub fn set_recycle_bin(&self, volume: &str, bin: RecycleBin) {
        let mut state = self.lock();
        if let Some(vol) = state.volume_by_id_mut(volume) {
            let items_bytes = vol.recycle_items_bytes();
            vol.recycle_max_bytes = bin.max_bytes;
            vol.recycle_nuke_on_delete = bin.nuke_on_delete;
            vol.recycle_base_used = bin.used_bytes.saturating_sub(items_bytes);
        }
    }

    /// Lässt zwei Pfade wie über eine Verknüpfung (Junction) dieselbe Datei meinen: [`Fs::same_file`] liefert für sie
    /// `true`. Der Inhalt bleibt getrennt gespeichert, Tests legen ihn an beiden Stellen gleich an.
    pub fn declare_same_file(&self, a: &Path, b: &Path) {
        let key = |path: &Path| path.to_string_lossy().to_lowercase().replace('/', "\\");
        let mut state = self.lock();
        state.same_pairs.push((key(a), key(b)));
    }

    /// Ändert die Kapazität, z. B. um nach „Platte voll“ wieder Platz zu schaffen.
    pub fn set_capacity(&self, volume: &str, capacity: u64) {
        let mut state = self.lock();
        if let Some(vol) = state.volume_by_id_mut(volume) {
            vol.capacity = capacity;
        }
    }

    /// Laufwerk abziehen: `mount_of` liefert `None`, jeder Zugriff auf Pfade unter seinem Buchstaben `DeviceGone`.
    pub fn unplug(&self, volume: &str) {
        let mut state = self.lock();
        if let Some(vol) = state.volume_by_id_mut(volume) {
            vol.mount = None;
        }
    }

    /// Laufwerk wieder anstecken, auch unter einem anderen Buchstaben. Inhalt unverändert.
    pub fn plug(&self, volume: &str, mount: &str) {
        let drive = parse_mount(mount);
        let mut state = self.lock();
        for existing in &mut state.volumes {
            if existing.mount == Some(drive) {
                existing.mount = None;
            }
        }
        if let Some(vol) = state.volume_by_id_mut(volume) {
            vol.mount = Some(drive);
            vol.last_mount = drive;
        }
    }

    /// Pfade auf einem abgezogenen Laufwerk gelten als nicht vorhanden statt als nicht erreichbar. So sieht es unter
    /// Windows aus, wenn inzwischen ein anderes Laufwerk denselben Buchstaben hat: Nur `mount_of` verrät es noch.
    pub fn set_unplugged_looks_missing(&self) {
        self.lock().looks_missing = true;
    }

    /// Behandelt die schon angelegten Dateien eines Laufwerks wie auf exFAT (`changed` ist immer 0), so wie beim
    /// Seestar.
    pub fn set_exfat(&self, volume: &str) {
        let mut state = self.lock();
        if let Some(vol) = state.volume_by_id_mut(volume) {
            for entry in vol.entries.values_mut() {
                if let FakeEntry::File(file) = entry {
                    file.exfat = true;
                }
            }
        }
    }

    /// Steckt ein Gerät wieder an, dem Windows eine neue Kennung gibt, wie beim Seestar. Inhalt und Zeiten bleiben, alle
    /// Datei-IDs sind neu.
    pub fn replug_as(&self, volume: &str, new_volume: &str, mount: &str) {
        let drive = parse_mount(mount);
        let mut state = self.lock();
        for existing in &mut state.volumes {
            if existing.mount == Some(drive) {
                existing.mount = None;
            }
        }
        let mut next_id = state.next_file_id;
        if let Some(vol) = state.volume_by_id_mut(volume) {
            vol.id = new_volume.to_owned();
            vol.mount = Some(drive);
            vol.last_mount = drive;
            for entry in vol.entries.values_mut() {
                if let FakeEntry::File(file) = entry {
                    file.file_id = next_id;
                    next_id += 1;
                }
            }
        }
        state.next_file_id = next_id;
    }

    /// Legt eine Datei samt fehlender Ordner an oder ersetzt sie (nur zum Einrichten im Test, zählt nicht als
    /// Operation und prüft keine Fehler).
    pub fn put(&self, path: &Path, content: &[u8]) {
        let parsed = match parse_path(path) {
            Ok(parsed) => parsed,
            Err(err) => panic!("Ungültiger Pfad in FakeFs::put: {err}"),
        };
        assert!(!parsed.lower.is_empty(), "FakeFs::put erwartet einen Dateipfad, nicht eine Wurzel");
        let mut state = self.lock();
        let Some(idx) = state.volume_index_by_mount_or_last(parsed.drive) else {
            panic!("Unbekanntes Laufwerk {} in FakeFs::put", parsed.drive);
        };
        let now = state.next_time();
        let file_id = state.next_id();
        let original_name = parsed.leaf_orig();
        let vol = &mut state.volumes[idx];
        vol.ensure_parent_dirs(&parsed.lower, &parsed.orig);
        vol.entries.insert(
            parsed.lower,
            FakeEntry::File(FakeFile {
                original_name,
                data: content.to_vec(),
                modified: now,
                changed: now,
                file_id,
                exfat: false,
            }),
        );
    }

    /// Legt einen Ordner samt fehlender übergeordneter an (nur zum Einrichten).
    pub fn put_dir(&self, path: &Path) {
        let parsed = match parse_path(path) {
            Ok(parsed) => parsed,
            Err(err) => panic!("Ungültiger Pfad in FakeFs::put_dir: {err}"),
        };
        if parsed.lower.is_empty() {
            return;
        }
        let mut state = self.lock();
        let Some(idx) = state.volume_index_by_mount_or_last(parsed.drive) else {
            panic!("Unbekanntes Laufwerk {} in FakeFs::put_dir", parsed.drive);
        };
        let original_name = parsed.leaf_orig();
        let vol = &mut state.volumes[idx];
        vol.ensure_parent_dirs(&parsed.lower, &parsed.orig);
        vol.entries
            .entry(parsed.lower)
            .or_insert(FakeEntry::Dir { original_name });
    }

    /// Legt einen Eintrag an, der wie eine Verknüpfung oder Abzweigung (`EntryKind::Other`) aussieht (nur zum
    /// Einrichten im Test, zählt nicht als Operation und prüft keine Fehler).
    pub fn put_other(&self, path: &Path) {
        let parsed = match parse_path(path) {
            Ok(parsed) => parsed,
            Err(err) => panic!("Ungültiger Pfad in FakeFs::put_other: {err}"),
        };
        assert!(!parsed.lower.is_empty(), "FakeFs::put_other erwartet keinen Wurzelpfad");
        let mut state = self.lock();
        let Some(idx) = state.volume_index_by_mount_or_last(parsed.drive) else {
            panic!("Unbekanntes Laufwerk {} in FakeFs::put_other", parsed.drive);
        };
        let original_name = parsed.leaf_orig();
        let vol = &mut state.volumes[idx];
        vol.ensure_parent_dirs(&parsed.lower, &parsed.orig);
        vol.entries.insert(parsed.lower, FakeEntry::Other { original_name });
    }

    /// Inhalt einer Datei, auch wenn ihr Laufwerk abgezogen ist (dann über den letzten Buchstaben).
    pub fn content(&self, path: &Path) -> Option<Vec<u8>> {
        let parsed = parse_path(path).ok()?;
        if parsed.lower.is_empty() {
            return None;
        }
        let state = self.lock();
        let vol = state.volume_by_mount_or_last(parsed.drive)?;
        match vol.entries.get(&parsed.lower) {
            Some(FakeEntry::File(file)) => Some(file.data.clone()),
            _ => None,
        }
    }

    pub fn stamp_of(&self, path: &Path) -> Option<FileStamp> {
        let parsed = parse_path(path).ok()?;
        if parsed.lower.is_empty() {
            return None;
        }
        let state = self.lock();
        let vol = state.volume_by_mount_or_last(parsed.drive)?;
        match vol.entries.get(&parsed.lower) {
            Some(FakeEntry::File(file)) => Some(file.stamp()),
            _ => None,
        }
    }

    /// Alle Dateien aller eingehängten Laufwerke mit Pfad unter dem aktuellen Buchstaben, sortiert.
    pub fn file_paths(&self) -> Vec<PathBuf> {
        let state = self.lock();
        let mut out = Vec::new();
        for vol in &state.volumes {
            let Some(mount) = vol.mount else {
                continue;
            };
            for (key, entry) in &vol.entries {
                if matches!(entry, FakeEntry::File(_)) {
                    out.push(vol.display_path(mount, key));
                }
            }
        }
        out.sort();
        out
    }

    /// Alle Ordner aller eingehängten Laufwerke (ohne die Wurzeln), sortiert.
    pub fn dir_paths(&self) -> Vec<PathBuf> {
        let state = self.lock();
        let mut out = Vec::new();
        for vol in &state.volumes {
            let Some(mount) = vol.mount else {
                continue;
            };
            for (key, entry) in &vol.entries {
                if matches!(entry, FakeEntry::Dir { .. }) {
                    out.push(vol.display_path(mount, key));
                }
            }
        }
        out.sort();
        out
    }

    /// Inhalt aller Papierkörbe: ursprünglicher Pfad und Inhalt, älteste zuerst.
    pub fn recycled(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let state = self.lock();
        let mut items: Vec<(u64, PathBuf, Vec<u8>)> = Vec::new();
        for vol in &state.volumes {
            for item in &vol.recycle_items {
                items.push((item.seq, item.original_path.clone(), item.data.clone()));
            }
        }
        items.sort_by_key(|(seq, _, _)| *seq);
        items.into_iter().map(|(_, path, data)| (path, data)).collect()
    }

    /// Zahl der bisherigen Operationen.
    pub fn ops(&self) -> u64 {
        self.lock().op_names.len() as u64
    }

    /// Namen aller bisherigen Operationen in ihrer Reihenfolge (Eintrag `i` ist Operation `i + 1`), so wie die
    /// Methode heißt: `"probe"`, `"copy_new"`, `"remove_file"` … Damit finden Tests die Nummer einer bestimmten
    /// Operation in einem fehlerfreien Lauf.
    pub fn op_names(&self) -> Vec<&'static str> {
        self.lock().op_names.clone()
    }

    /// Pfade der bisherigen Operationen, parallel zu [`FakeFs::op_names`] (bei `rename_new` das Ziel).
    pub fn op_paths(&self) -> Vec<PathBuf> {
        self.lock().op_paths.clone()
    }

    pub fn inject(&self, fault: Fault) {
        self.lock().faults.push(fault);
    }

    /// Entfernt alle Fehler und beendet einen simulierten Absturz („Neustart“). Abgezogene Laufwerke bleiben
    /// abgezogen, offene Sperren (`LockBefore`) enden.
    pub fn clear_faults(&self) {
        let mut state = self.lock();
        state.faults.clear();
        state.crashed = false;
        state.locked.clear();
    }

    /// Prüfung, die nach jeder verändernden Operation läuft (auch nach eingespielten Änderungen). Fehlschläge werden
    /// gesammelt ([`FakeFs::violations`]), nicht als Panik geworfen.
    pub fn set_invariant(&self, check: impl Fn(&FakeView<'_>) -> Result<(), String> + Send + Sync + 'static) {
        let mut state = self.lock();
        state.invariant = Some(Box::new(check));
    }

    pub fn violations(&self) -> Vec<String> {
        self.lock().violations.clone()
    }
}

fn device_gone(path: &Path) -> FsError {
    FsError::new(
        FsErrorKind::DeviceGone,
        path,
        format!("{}: das Laufwerk ist nicht erreichbar", path.display()),
    )
}

fn not_found(path: &Path) -> FsError {
    FsError::new(FsErrorKind::NotFound, path, format!("{}: nicht gefunden", path.display()))
}

fn already_exists(path: &Path) -> FsError {
    FsError::new(FsErrorKind::AlreadyExists, path, format!("{}: gibt es schon", path.display()))
}

fn in_use(path: &Path) -> FsError {
    FsError::new(
        FsErrorKind::InUse,
        path,
        format!("{}: ein anderes Programm benutzt die Datei", path.display()),
    )
}

impl Fs for FakeFs {
    fn volume_of(&self, path: &Path) -> Result<String, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("volume_of", path)?;
        let result = (|| {
            let parsed = parse_path(path)?;
            let vol = state.volume_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            if !parsed.lower.is_empty() && !vol.entries.contains_key(&parsed.lower) {
                return Err(not_found(path));
            }
            Ok(vol.id.clone())
        })();
        state.finish_op(op_num, path, false, result)
    }

    fn mount_of(&self, volume: &str) -> Option<PathBuf> {
        let state = self.lock();
        let vol = state.volume_by_id(volume)?;
        vol.mount.map(|drive| PathBuf::from(format!("{drive}:\\")))
    }

    fn free_bytes(&self, path: &Path) -> Result<u64, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("free_bytes", path)?;
        let result = (|| {
            let parsed = parse_path(path)?;
            let vol = state.volume_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            Ok(vol.free_bytes())
        })();
        state.finish_op(op_num, path, false, result)
    }

    fn probe(&self, path: &Path) -> Result<Option<EntryKind>, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("probe", path)?;
        let result = (|| {
            let parsed = parse_path(path)?;
            let vol = match state.volume_by_mount(parsed.drive) {
                Some(vol) => vol,
                None if state.looks_missing => return Ok(None),
                None => return Err(device_gone(path)),
            };
            if parsed.lower.is_empty() {
                return Ok(Some(EntryKind::Dir));
            }
            Ok(vol.entries.get(&parsed.lower).map(FakeEntry::kind))
        })();
        state.finish_op(op_num, path, false, result)
    }

    fn list_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("list_dir", dir)?;
        let result = (|| {
            let parsed = parse_path(dir)?;
            let vol = state.volume_by_mount(parsed.drive).ok_or_else(|| device_gone(dir))?;
            if !parsed.lower.is_empty() {
                match vol.entries.get(&parsed.lower) {
                    Some(FakeEntry::Dir { .. }) => {}
                    None => return Err(not_found(dir)),
                    Some(_) => {
                        return Err(FsError::new(
                            FsErrorKind::Other,
                            dir,
                            format!("{}: ist kein Ordner", dir.display()),
                        ));
                    }
                }
            }
            let depth = parsed.lower.len();
            let mut entries = Vec::new();
            for (key, entry) in &vol.entries {
                if key.len() == depth + 1 && key[..depth] == parsed.lower[..] {
                    entries.push(DirEntry {
                        name: entry.original_name().to_owned(),
                        kind: entry.kind(),
                    });
                }
            }
            Ok(entries)
        })();
        state.finish_op(op_num, dir, false, result)
    }

    fn create_dir(&self, dir: &Path) -> Result<(), FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("create_dir", dir)?;
        let mut mutated = false;
        let result = (|| {
            let parsed = parse_path(dir)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(dir))?;
            if parsed.lower.is_empty() {
                return Err(already_exists(dir));
            }
            if state.volumes[idx].entries.contains_key(&parsed.lower) {
                return Err(already_exists(dir));
            }
            if !state.volumes[idx].parent_is_dir(&parsed.lower) {
                return Err(not_found(dir));
            }
            let original_name = parsed.leaf_orig();
            state.volumes[idx].entries.insert(parsed.lower, FakeEntry::Dir { original_name });
            state.next_time();
            mutated = true;
            Ok(())
        })();
        state.finish_op(op_num, dir, mutated, result)
    }

    fn copy_new(&self, src: &Path, dst: &Path, tick: Tick<'_>) -> Result<(Hash, FileStamp), FsError> {
        let (op_num, src_data, src_stamp, dst_vol_id, dst_parsed, dst_free, corrupt) = {
            let mut state = self.lock();
            let op_num = state.begin_op("copy_new", dst)?;

            let prep = (|| {
                let src_parsed = parse_path(src)?;
                let dst_parsed = parse_path(dst)?;
                let src_idx =
                    state.volume_index_by_mount(src_parsed.drive).ok_or_else(|| device_gone(src))?;
                let dst_idx =
                    state.volume_index_by_mount(dst_parsed.drive).ok_or_else(|| device_gone(dst))?;

                if src_parsed.lower.is_empty() {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        src,
                        format!("{}: Quelle ist ein Ordner", src.display()),
                    ));
                }
                let src_vol_id = state.volumes[src_idx].id.clone();
                let (src_data, src_stamp) = match state.volumes[src_idx].entries.get(&src_parsed.lower) {
                    Some(FakeEntry::File(file)) => {
                        if state.is_locked(&src_vol_id, &src_parsed.lower) {
                            return Err(in_use(src));
                        }
                        (file.data.clone(), file.stamp())
                    }
                    None => return Err(not_found(src)),
                    Some(_) => {
                        return Err(FsError::new(
                            FsErrorKind::Other,
                            src,
                            format!("{}: Quelle ist keine Datei", src.display()),
                        ));
                    }
                };

                if dst_parsed.lower.is_empty() {
                    return Err(already_exists(dst));
                }
                if state.volumes[dst_idx].entries.contains_key(&dst_parsed.lower) {
                    return Err(already_exists(dst));
                }
                if !state.volumes[dst_idx].parent_is_dir(&dst_parsed.lower) {
                    return Err(not_found(dst));
                }

                let dst_vol_id = state.volumes[dst_idx].id.clone();
                let dst_free = state.volumes[dst_idx].free_bytes();
                Ok((src_data, src_stamp, dst_vol_id, dst_parsed, dst_free))
            })();

            let (src_data, src_stamp, dst_vol_id, dst_parsed, dst_free) = match prep {
                Ok(values) => values,
                Err(err) => return state.finish_op(op_num, dst, false, Err(err)),
            };

            if state.has_crash_mid_write(op_num) {
                let half = src_data.len() / 2;
                let write_len = (half as u64).min(dst_free) as usize;
                let now = state.next_time();
                let file_id = state.next_id();
                let original_name = dst_parsed.leaf_orig();
                if let Some(vol) = state.volume_by_id_mut(&dst_vol_id) {
                    vol.entries.insert(
                        dst_parsed.lower,
                        FakeEntry::File(FakeFile {
                            original_name,
                            data: src_data[..write_len].to_vec(),
                            modified: src_stamp.modified,
                            changed: now,
                            file_id,
                            exfat: false,
                        }),
                    );
                }
                state.check_invariant(op_num);
                state.crashed = true;
                return Err(FsError::new(
                    FsErrorKind::Crashed,
                    dst,
                    format!("Simulierter Absturz beim Kopieren (Operation {op_num})"),
                ));
            }

            let corrupt = state.has_corrupt_write(op_num);
            (op_num, src_data, src_stamp, dst_vol_id, dst_parsed, dst_free, corrupt)
        };

        // Sperre während `tick` freigeben, damit Rückrufe im Test nicht blockieren.
        let mut written = 0usize;
        let mut cancelled = false;
        let mut disk_full = false;
        while written < src_data.len() {
            let chunk = (src_data.len() - written).min(CHUNK_BYTES);
            let remaining_space = dst_free.saturating_sub(written as u64);
            if remaining_space < chunk as u64 {
                written += remaining_space as usize;
                disk_full = true;
                break;
            }
            written += chunk;
            if !tick(chunk as u64) {
                cancelled = true;
                break;
            }
        }

        let mut state = self.lock();
        let now = state.next_time();
        let file_id = state.next_id();
        let original_name = dst_parsed.leaf_orig();

        if cancelled {
            if let Some(vol) = state.volume_by_id_mut(&dst_vol_id) {
                vol.entries.insert(
                    dst_parsed.lower,
                    FakeEntry::File(FakeFile {
                        original_name,
                        data: src_data[..written].to_vec(),
                        modified: src_stamp.modified,
                        changed: now,
                        file_id,
                        exfat: false,
                    }),
                );
            }
            return state.finish_op(
                op_num,
                dst,
                true,
                Err(FsError::new(
                    FsErrorKind::Cancelled,
                    dst,
                    format!("{}: abgebrochen", dst.display()),
                )),
            );
        }

        if disk_full {
            if let Some(vol) = state.volume_by_id_mut(&dst_vol_id) {
                vol.entries.insert(
                    dst_parsed.lower,
                    FakeEntry::File(FakeFile {
                        original_name,
                        data: src_data[..written].to_vec(),
                        modified: src_stamp.modified,
                        changed: now,
                        file_id,
                        exfat: false,
                    }),
                );
            }
            return state.finish_op(
                op_num,
                dst,
                true,
                Err(FsError::new(
                    FsErrorKind::DiskFull,
                    dst,
                    format!("{}: die Platte ist voll", dst.display()),
                )),
            );
        }

        let hash = Hash::of(&src_data);
        let mut dst_data = src_data;
        if corrupt && !dst_data.is_empty() {
            let mid = dst_data.len() / 2;
            dst_data[mid] ^= 0x01;
        }
        if let Some(vol) = state.volume_by_id_mut(&dst_vol_id) {
            vol.entries.insert(
                dst_parsed.lower,
                FakeEntry::File(FakeFile {
                    original_name,
                    data: dst_data,
                    modified: src_stamp.modified,
                    changed: now,
                    file_id,
                    exfat: false,
                }),
            );
        }
        state.finish_op(op_num, dst, true, Ok((hash, src_stamp)))
    }

    fn hash_uncached(
        &self,
        path: &Path,
        offset: u64,
        len: Option<u64>,
        tick: Tick<'_>,
    ) -> Result<(Hash, FileStamp), FsError> {
        let (op_num, slice_data, stamp) = {
            let mut state = self.lock();
            let op_num = state.begin_op("hash_uncached", path)?;
            let prep = (|| {
                let parsed = parse_path(path)?;
                let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
                if parsed.lower.is_empty() {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        path,
                        format!("{}: ist ein Ordner", path.display()),
                    ));
                }
                let vol_id = state.volumes[idx].id.clone();
                let (data, stamp) = match state.volumes[idx].entries.get(&parsed.lower) {
                    Some(FakeEntry::File(file)) => {
                        if state.is_locked(&vol_id, &parsed.lower) {
                            return Err(in_use(path));
                        }
                        (&file.data, file.stamp())
                    }
                    None => return Err(not_found(path)),
                    Some(_) => {
                        return Err(FsError::new(
                            FsErrorKind::Other,
                            path,
                            format!("{}: ist keine Datei", path.display()),
                        ));
                    }
                };
                let file_len = data.len() as u64;
                if offset > file_len {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        path,
                        format!("{}: Bereich liegt außerhalb der Datei", path.display()),
                    ));
                }
                let end = match len {
                    Some(n) => offset.checked_add(n).ok_or_else(|| {
                        FsError::new(
                            FsErrorKind::Other,
                            path,
                            format!("{}: Bereichsüberlauf", path.display()),
                        )
                    })?,
                    None => file_len,
                };
                if end > file_len {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        path,
                        format!("{}: Datei ist kürzer als der angeforderte Bereich", path.display()),
                    ));
                }
                let start_usize = usize::try_from(offset).map_err(|_| {
                    FsError::new(FsErrorKind::Other, path, format!("{}: Bereich zu groß", path.display()))
                })?;
                let end_usize = usize::try_from(end).map_err(|_| {
                    FsError::new(FsErrorKind::Other, path, format!("{}: Bereich zu groß", path.display()))
                })?;
                Ok((data[start_usize..end_usize].to_vec(), stamp))
            })();

            match prep {
                Ok((data, stamp)) => (op_num, data, stamp),
                Err(err) => return state.finish_op(op_num, path, false, Err(err)),
            }
        };

        let mut hasher = blake3::Hasher::new();
        for chunk in slice_data.chunks(CHUNK_BYTES) {
            hasher.update(chunk);
            if !tick(chunk.len() as u64) {
                let mut state = self.lock();
                return state.finish_op(
                    op_num,
                    path,
                    false,
                    Err(FsError::new(
                        FsErrorKind::Cancelled,
                        path,
                        format!("{}: abgebrochen", path.display()),
                    )),
                );
            }
        }
        let hash = Hash(*hasher.finalize().as_bytes());
        let mut state = self.lock();
        state.finish_op(op_num, path, false, Ok((hash, stamp)))
    }

    fn read_head(&self, path: &Path, max: usize) -> Result<Vec<u8>, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("read_head", path)?;
        let result = (|| {
            let parsed = parse_path(path)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            match state.volumes[idx].entries.get(&parsed.lower) {
                Some(FakeEntry::File(file)) => Ok(file.data[..file.data.len().min(max)].to_vec()),
                None => Err(not_found(path)),
                Some(_) => Err(FsError::new(
                    FsErrorKind::Other,
                    path,
                    format!("{}: ist keine Datei", path.display()),
                )),
            }
        })();
        state.finish_op(op_num, path, false, result)
    }

    fn rename_new(&self, from: &Path, to: &Path) -> Result<(), FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("rename_new", to)?;
        let mut mutated = false;
        let result = (|| {
            let from_parsed = parse_path(from)?;
            let to_parsed = parse_path(to)?;
            let from_idx =
                state.volume_index_by_mount(from_parsed.drive).ok_or_else(|| device_gone(from))?;
            let to_idx = state.volume_index_by_mount(to_parsed.drive).ok_or_else(|| device_gone(to))?;
            if from_idx != to_idx {
                return Err(FsError::new(
                    FsErrorKind::Other,
                    to,
                    format!(
                        "{}: Umbenennen über verschiedene Laufwerke ist nicht möglich",
                        to.display()
                    ),
                ));
            }
            if from_parsed.lower.is_empty() {
                return Err(FsError::new(
                    FsErrorKind::Other,
                    from,
                    format!("{}: Wurzelordner kann nicht umbenannt werden", from.display()),
                ));
            }
            if to_parsed.lower.is_empty() {
                return Err(already_exists(to));
            }
            match state.volumes[from_idx].entries.get(&from_parsed.lower) {
                Some(FakeEntry::File(_)) => {
                    if state.is_locked(&state.volumes[from_idx].id, &from_parsed.lower) {
                        return Err(in_use(from));
                    }
                }
                None => return Err(not_found(from)),
                Some(_) => {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        from,
                        format!("{}: Quelle ist keine Datei", from.display()),
                    ));
                }
            }
            if state.volumes[to_idx].entries.contains_key(&to_parsed.lower) {
                return Err(already_exists(to));
            }
            if !state.volumes[to_idx].parent_is_dir(&to_parsed.lower) {
                return Err(not_found(to));
            }
            let now = state.next_time();
            let new_name = to_parsed.leaf_orig();
            if let Some(FakeEntry::File(mut file)) = state.volumes[from_idx].entries.remove(&from_parsed.lower) {
                file.original_name = new_name;
                file.changed = now;
                state.volumes[to_idx].entries.insert(to_parsed.lower, FakeEntry::File(file));
                mutated = true;
            }
            Ok(())
        })();
        state.finish_op(op_num, to, mutated, result)
    }

    fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("remove_file", path)?;
        let mut mutated = false;
        let result = (|| {
            let parsed = parse_path(path)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            if parsed.lower.is_empty() {
                return Err(FsError::new(
                    FsErrorKind::AccessDenied,
                    path,
                    format!("{}: Wurzelordner kann nicht als Datei gelöscht werden", path.display()),
                ));
            }
            let vol_id = state.volumes[idx].id.clone();
            match state.volumes[idx].entries.get(&parsed.lower) {
                Some(FakeEntry::File(_)) => {
                    if state.is_locked(&vol_id, &parsed.lower) {
                        return Err(in_use(path));
                    }
                }
                None => return Err(not_found(path)),
                Some(_) => {
                    return Err(FsError::new(
                        FsErrorKind::AccessDenied,
                        path,
                        format!("{}: Zugriff verweigert (keine Datei)", path.display()),
                    ));
                }
            }
            state.volumes[idx].entries.remove(&parsed.lower);
            state.next_time();
            mutated = true;
            Ok(())
        })();
        state.finish_op(op_num, path, mutated, result)
    }

    fn remove_if_unchanged(&self, path: &Path, expected: &FileStamp) -> Result<bool, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("remove_if_unchanged", path)?;
        let mut mutated = false;
        let result = (|| {
            let parsed = parse_path(path)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            let vol_id = state.volumes[idx].id.clone();
            let stamp = match state.volumes[idx].entries.get(&parsed.lower) {
                Some(FakeEntry::File(file)) => file.stamp(),
                None => return Err(not_found(path)),
                Some(_) => {
                    return Err(FsError::new(
                        FsErrorKind::AccessDenied,
                        path,
                        format!("{}: Zugriff verweigert (keine Datei)", path.display()),
                    ));
                }
            };
            if state.is_locked(&vol_id, &parsed.lower) {
                return Err(in_use(path));
            }
            if stamp != *expected {
                return Ok(false);
            }
            state.volumes[idx].entries.remove(&parsed.lower);
            state.next_time();
            mutated = true;
            Ok(true)
        })();
        state.finish_op(op_num, path, mutated, result)
    }

    fn same_file(&self, a: &Path, b: &Path) -> Result<bool, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("same_file", b)?;
        let result = (|| {
            let (Some(first), Some(second)) = (state.entry_exists(a)?, state.entry_exists(b)?) else {
                return Ok(false);
            };
            if first == second {
                return Ok(true);
            }
            let key = |path: &Path| path.to_string_lossy().to_lowercase().replace('/', "\\");
            let (key_a, key_b) = (key(a), key(b));
            Ok(state.same_pairs.iter().any(|(x, y)| (*x == key_a && *y == key_b) || (*x == key_b && *y == key_a)))
        })();
        state.finish_op(op_num, b, false, result)
    }

    fn remove_empty_dir(&self, dir: &Path) -> Result<(), FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("remove_empty_dir", dir)?;
        let mut mutated = false;
        let result = (|| {
            let parsed = parse_path(dir)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(dir))?;
            if parsed.lower.is_empty() {
                return Err(FsError::new(
                    FsErrorKind::AccessDenied,
                    dir,
                    format!("{}: Wurzelordner kann nicht gelöscht werden", dir.display()),
                ));
            }
            match state.volumes[idx].entries.get(&parsed.lower) {
                Some(FakeEntry::Dir { .. }) => {}
                None => return Err(not_found(dir)),
                Some(_) => {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        dir,
                        format!("{}: ist kein Ordner", dir.display()),
                    ));
                }
            }
            if state.volumes[idx].has_children(&parsed.lower) {
                return Err(FsError::new(
                    FsErrorKind::NotEmpty,
                    dir,
                    format!("{}: der Ordner ist nicht leer", dir.display()),
                ));
            }
            state.volumes[idx].entries.remove(&parsed.lower);
            state.next_time();
            mutated = true;
            Ok(())
        })();
        state.finish_op(op_num, dir, mutated, result)
    }

    fn write_new(&self, path: &Path, text: &str) -> Result<(), FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("write_new", path)?;
        let mut mutated = false;
        let result = (|| {
            let parsed = parse_path(path)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            if parsed.lower.is_empty() {
                return Err(already_exists(path));
            }
            if state.volumes[idx].entries.contains_key(&parsed.lower) {
                return Err(already_exists(path));
            }
            if !state.volumes[idx].parent_is_dir(&parsed.lower) {
                return Err(not_found(path));
            }

            let bytes = text.as_bytes();
            let free = state.volumes[idx].free_bytes();
            let original_name = parsed.leaf_orig();

            if state.has_crash_mid_write(op_num) {
                let half = bytes.len() / 2;
                let write_len = (half as u64).min(free) as usize;
                let now = state.next_time();
                let file_id = state.next_id();
                state.volumes[idx].entries.insert(
                    parsed.lower,
                    FakeEntry::File(FakeFile {
                        original_name,
                        data: bytes[..write_len].to_vec(),
                        modified: now,
                        changed: now,
                        file_id,
                        exfat: false,
                    }),
                );
                state.check_invariant(op_num);
                state.crashed = true;
                return Err(FsError::new(
                    FsErrorKind::Crashed,
                    path,
                    format!("Simulierter Absturz beim Schreiben (Operation {op_num})"),
                ));
            }

            let now = state.next_time();
            let file_id = state.next_id();
            if (bytes.len() as u64) > free {
                let write_len = free as usize;
                state.volumes[idx].entries.insert(
                    parsed.lower,
                    FakeEntry::File(FakeFile {
                        original_name,
                        data: bytes[..write_len].to_vec(),
                        modified: now,
                        changed: now,
                        file_id,
                        exfat: false,
                    }),
                );
                mutated = true;
                return Err(FsError::new(
                    FsErrorKind::DiskFull,
                    path,
                    format!("{}: die Platte ist voll", path.display()),
                ));
            }

            state.volumes[idx].entries.insert(
                parsed.lower,
                FakeEntry::File(FakeFile {
                    original_name,
                    data: bytes.to_vec(),
                    modified: now,
                    changed: now,
                    file_id,
                    exfat: false,
                }),
            );
            mutated = true;
            Ok(())
        })();

        // Bei CrashMidWrite wurde bereits geprüft und `crashed` gesetzt.
        if matches!(&result, Err(err) if err.kind == FsErrorKind::Crashed) {
            return result;
        }
        state.finish_op(op_num, path, mutated, result)
    }

    fn recycle_bin(&self, volume: &str) -> Result<RecycleBin, FsError> {
        let mut state = self.lock();
        let vol_path = Path::new(volume);
        let op_num = state.begin_op("recycle_bin", vol_path)?;
        let result = (|| {
            let vol = state.volume_by_id(volume).ok_or_else(|| device_gone(vol_path))?;
            if vol.mount.is_none() {
                return Err(device_gone(vol_path));
            }
            Ok(RecycleBin {
                max_bytes: vol.recycle_max_bytes,
                used_bytes: vol.recycle_used_bytes(),
                nuke_on_delete: vol.recycle_nuke_on_delete,
            })
        })();
        state.finish_op(op_num, vol_path, false, result)
    }

    fn recycle(&self, path: &Path) -> Result<RecycleOutcome, FsError> {
        let mut state = self.lock();
        let op_num = state.begin_op("recycle", path)?;
        let mut mutated = false;
        let result = (|| {
            let parsed = parse_path(path)?;
            let idx = state.volume_index_by_mount(parsed.drive).ok_or_else(|| device_gone(path))?;
            if parsed.lower.is_empty() {
                return Err(FsError::new(
                    FsErrorKind::AccessDenied,
                    path,
                    format!("{}: Wurzelordner kann nicht in den Papierkorb", path.display()),
                ));
            }
            let vol_id = state.volumes[idx].id.clone();
            match state.volumes[idx].entries.get(&parsed.lower) {
                Some(FakeEntry::File(_)) => {
                    if state.is_locked(&vol_id, &parsed.lower) {
                        return Err(in_use(path));
                    }
                }
                None => return Err(not_found(path)),
                Some(_) => {
                    return Err(FsError::new(
                        FsErrorKind::AccessDenied,
                        path,
                        format!("{}: Zugriff verweigert (keine Datei)", path.display()),
                    ));
                }
            }

            let original_path = state.volumes[idx].display_path(parsed.drive, &parsed.lower);
            let destroy_fault = state.has_recycle_destroys();
            let recycle_seq = state.next_recycle_seq();
            state.next_time();

            let vol = &mut state.volumes[idx];
            let Some(FakeEntry::File(file)) = vol.entries.remove(&parsed.lower) else {
                return Err(not_found(path));
            };
            mutated = true;

            let file_size = file.data.len() as u64;
            if vol.recycle_nuke_on_delete || file_size > vol.recycle_max_bytes || destroy_fault {
                return Ok(RecycleOutcome::Destroyed);
            }

            vol.recycle_items.push_back(RecycledEntry {
                seq: recycle_seq,
                original_path,
                data: file.data,
            });
            // Älteste Einträge fallen heraus, wenn die Obergrenze überschritten wird.
            let overflow = vol.recycle_used_bytes().saturating_sub(vol.recycle_max_bytes);
            if overflow > 0 {
                let drop_from_base = vol.recycle_base_used.min(overflow);
                vol.recycle_base_used -= drop_from_base;
            }
            while vol.recycle_used_bytes() > vol.recycle_max_bytes {
                if vol.recycle_items.pop_front().is_none() {
                    break;
                }
            }
            Ok(RecycleOutcome::InBin)
        })();
        state.finish_op(op_num, path, mutated, result)
    }
}
