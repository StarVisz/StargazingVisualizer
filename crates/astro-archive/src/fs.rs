//! Schnittstelle zum Dateisystem. Alles, was Dateien liest, schreibt oder löscht, geht hier durch.
//!
//! Pfade sind immer absolute Windows-Pfade (`D:\Rohdaten\Sichelnebel\lights\Light_001.fit`). Groß- und
//! Kleinschreibung zählt nicht, wie unter Windows. Eine Methode ändert nie etwas außerhalb des Pfades, den sie
//! bekommt, und überschreibt nie eine vorhandene Datei.

use std::fmt;
use std::path::{Component, Path, PathBuf};

/// BLAKE3-Prüfsumme.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    pub fn of(bytes: &[u8]) -> Hash {
        Hash(*blake3::hash(bytes).as_bytes())
    }

    /// 64 Hexzeichen in Kleinbuchstaben, wie `b3sum` sie schreibt.
    pub fn to_hex(&self) -> String {
        let mut text = String::with_capacity(64);
        for byte in self.0 {
            text.push(char::from(HEX[usize::from(byte >> 4)]));
            text.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        text
    }

    /// Liest 64 Hexzeichen (Groß- oder Kleinbuchstaben). Alles andere ergibt `None`.
    pub fn from_hex(text: &str) -> Option<Hash> {
        let bytes = text.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (index, pair) in bytes.chunks_exact(2).enumerate() {
            out[index] = (hex_value(pair[0])? << 4) | hex_value(pair[1])?;
        }
        Some(Hash(out))
    }
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// Was eine Datei ausmacht, ohne sie zu lesen. Ändert ein Programm die Datei, ändert sich mindestens `changed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileStamp {
    pub size: u64,
    /// Letzte Änderung des Inhalts als FILETIME (100 ns seit 1601, UTC). Programme können sie zurücksetzen.
    pub modified: i64,
    /// NTFS-ChangeTime als FILETIME: letzte Änderung an Inhalt oder Metadaten. Übliche Programme setzen sie nicht
    /// zurück. Lesen ändert sie nicht.
    pub changed: i64,
    /// Datei-ID auf dem Laufwerk (NTFS 64 Bit, ReFS 128 Bit). Bleibt beim Umbenennen gleich, eine neue Datei bekommt
    /// eine neue.
    pub file_id: u128,
}

impl FileStamp {
    /// Datei-ID als 32 Hexzeichen, so steht sie im Auftragsbuch.
    pub fn file_id_hex(&self) -> String {
        format!("{:032x}", self.file_id)
    }

    pub fn parse_file_id(text: &str) -> Option<u128> {
        if text.is_empty() || text.len() > 32 {
            return None;
        }
        u128::from_str_radix(text, 16).ok()
    }
}

/// Eintrag eines Ordners.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File(FileStamp),
    Dir,
    /// Verknüpfung, Abzweigung (reparse point) oder Gerät. Wird nie kopiert, gelöscht oder betreten.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsErrorKind {
    /// Datei oder Ordner fehlt. Fehlt das ganze Laufwerk, kommt [`FsErrorKind::DeviceGone`], aber nur, solange kein
    /// anderes denselben Buchstaben hat: Wer aus „fehlt“ etwas schließt, prüft vorher mit [`Fs::mount_of`], ob das
    /// Laufwerk noch unter demselben Buchstaben da ist.
    NotFound,
    /// Das Ziel gibt es schon. Es wurde nicht verändert.
    AlreadyExists,
    DiskFull,
    /// Das Laufwerk ist nicht (mehr) erreichbar.
    DeviceGone,
    /// Ein anderes Programm hat die Datei geöffnet.
    InUse,
    /// Keine Berechtigung oder schreibgeschützt.
    AccessDenied,
    /// Der Ordner ist nicht leer und bleibt deshalb.
    NotEmpty,
    /// Der Nutzer hat abgebrochen (über [`Tick`]).
    Cancelled,
    /// Nur [`crate::fake::FakeFs`]: simulierter Absturz. Wer das sieht, hört sofort auf und schreibt nichts mehr ins
    /// Auftragsbuch, genau wie ein Programm, das gerade abstürzt.
    Crashed,
    /// Alles andere, z. B. ein Lesefehler der Platte.
    Other,
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct FsError {
    pub kind: FsErrorKind,
    pub path: PathBuf,
    /// Deutsche Meldung samt Pfad, so kann sie der Nutzer lesen.
    pub message: String,
}

impl FsError {
    pub fn new(kind: FsErrorKind, path: &Path, message: impl Into<String>) -> FsError {
        FsError { kind, path: path.to_path_buf(), message: message.into() }
    }

    /// Übersetzt einen Fehler von `std::fs` oder der Windows-API.
    pub fn from_io(error: &std::io::Error, path: &Path) -> FsError {
        let kind = kind_at(path, match error.raw_os_error() {
            Some(code) => kind_from_os_error(code),
            None => match error.kind() {
                std::io::ErrorKind::NotFound => FsErrorKind::NotFound,
                std::io::ErrorKind::AlreadyExists => FsErrorKind::AlreadyExists,
                std::io::ErrorKind::PermissionDenied => FsErrorKind::AccessDenied,
                std::io::ErrorKind::StorageFull => FsErrorKind::DiskFull,
                std::io::ErrorKind::DirectoryNotEmpty => FsErrorKind::NotEmpty,
                _ => FsErrorKind::Other,
            },
        });
        let what = match kind {
            FsErrorKind::NotFound => "nicht gefunden",
            FsErrorKind::AlreadyExists => "gibt es schon",
            FsErrorKind::DiskFull => "die Platte ist voll",
            FsErrorKind::DeviceGone => "das Laufwerk ist nicht erreichbar",
            FsErrorKind::InUse => "ein anderes Programm benutzt die Datei",
            FsErrorKind::AccessDenied => "Zugriff verweigert",
            FsErrorKind::NotEmpty => "der Ordner ist nicht leer",
            FsErrorKind::Cancelled => "abgebrochen",
            FsErrorKind::Crashed => "Absturz",
            FsErrorKind::Other => "Fehler",
        };
        FsError::new(kind, path, format!("{}: {what} ({error})", path.display()))
    }
}

/// Windows meldet für jeden Pfad auf einem abgezogenen Laufwerk „nicht gefunden“. Daraus darf nie folgen, dass nur die
/// Datei fehlt: Gibt es auch die Wurzel nicht, fehlt das Laufwerk (unabhängige Prüfung 33, B2 bis B4).
pub(crate) fn kind_at(path: &Path, kind: FsErrorKind) -> FsErrorKind {
    if kind != FsErrorKind::NotFound {
        return kind;
    }
    let root: PathBuf = path.components().take_while(|part| matches!(part, Component::Prefix(_) | Component::RootDir)).collect();
    if !root.as_os_str().is_empty() && std::fs::symlink_metadata(&root).is_err() {
        FsErrorKind::DeviceGone
    } else {
        FsErrorKind::NotFound
    }
}

/// Ordnet einen Windows-Fehlercode einer Fehlerart zu.
pub fn kind_from_os_error(code: i32) -> FsErrorKind {
    match code {
        // ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_BAD_NETPATH, ERROR_BAD_PATHNAME
        2 | 3 | 53 | 161 => FsErrorKind::NotFound,
        // ERROR_FILE_EXISTS, ERROR_ALREADY_EXISTS
        80 | 183 => FsErrorKind::AlreadyExists,
        // ERROR_HANDLE_DISK_FULL, ERROR_DISK_FULL
        39 | 112 => FsErrorKind::DiskFull,
        // ERROR_INVALID_DRIVE, ERROR_NOT_READY, ERROR_DEV_NOT_EXIST, ERROR_DEVICE_HARDWARE_ERROR,
        // ERROR_UNRECOGNIZED_VOLUME, ERROR_IO_DEVICE, ERROR_DEVICE_NOT_CONNECTED, ERROR_NO_MEDIA_IN_DRIVE
        15 | 21 | 55 | 483 | 1005 | 1117 | 1167 | 1112 => FsErrorKind::DeviceGone,
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION, ERROR_USER_MAPPED_FILE
        32 | 33 | 1224 => FsErrorKind::InUse,
        // ERROR_ACCESS_DENIED, ERROR_WRITE_PROTECT
        5 | 19 => FsErrorKind::AccessDenied,
        // ERROR_DIR_NOT_EMPTY
        145 => FsErrorKind::NotEmpty,
        // ERROR_CANCELLED: der Nutzer hat eine Windows-Rückfrage abgelehnt. ERROR_OPERATION_ABORTED (995) dagegen
        // kann auch ein abgebrochener Lesevorgang sein (Laufwerk weg) und ist deshalb kein Abbruch durch den Nutzer.
        1223 => FsErrorKind::Cancelled,
        _ => FsErrorKind::Other,
    }
}

/// Wird beim Lesen und Schreiben großer Dateien nach jedem Block mit der Zahl neuer Bytes aufgerufen. Gibt die
/// Funktion `false` zurück, endet die Operation mit [`FsErrorKind::Cancelled`].
pub type Tick<'a> = &'a mut dyn FnMut(u64) -> bool;

/// Papierkorb eines Laufwerks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecycleBin {
    /// Obergrenze aus den Windows-Einstellungen. Größere Dateien würde Windows endgültig löschen.
    pub max_bytes: u64,
    /// Belegung jetzt. Was über die Obergrenze hinausgeht, löscht Windows von den ältesten Einträgen an endgültig.
    pub used_bytes: u64,
    /// „Dateien sofort löschen“ ist eingeschaltet: Es gibt keinen Papierkorb.
    pub nuke_on_delete: bool,
}

/// Was beim Verschieben in den Papierkorb passiert ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecycleOutcome {
    /// Liegt im Papierkorb und lässt sich wiederherstellen.
    InBin,
    /// Windows hat die Datei endgültig gelöscht. Darf nie vorkommen, der Auftrag hält sofort an.
    Destroyed,
}

/// Dateisystem für Aufträge. [`crate::win::WinFs`] ist das echte, [`crate::fake::FakeFs`] eines im Speicher.
pub trait Fs: Send + Sync {
    /// Kennung des Laufwerks, auf dem `path` liegt, z. B. `\\?\Volume{12345678-…}\`. `path` muss existieren.
    fn volume_of(&self, path: &Path) -> Result<String, FsError>;

    /// Aktueller Einhängepunkt (z. B. `D:\`) eines Laufwerks, `None`, wenn es fehlt. Ändert nichts, zählt bei
    /// [`crate::fake::FakeFs`] nicht als Operation.
    fn mount_of(&self, volume: &str) -> Option<PathBuf>;

    /// Freier Platz auf dem Laufwerk von `path` (für den Nutzer verfügbar).
    fn free_bytes(&self, path: &Path) -> Result<u64, FsError>;

    /// Was unter `path` liegt, `Ok(None)`, wenn nichts. Folgt keinen Verknüpfungen.
    fn probe(&self, path: &Path) -> Result<Option<EntryKind>, FsError>;

    /// Einträge eines Ordners, nicht rekursiv, sortiert nach Namen ohne Beachtung der Groß-/Kleinschreibung.
    fn list_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError>;

    /// Legt einen einzelnen Ordner an. Der übergeordnete muss existieren. `AlreadyExists`, wenn es ihn gibt.
    fn create_dir(&self, dir: &Path) -> Result<(), FsError>;

    /// Kopiert `src` nach `dst`. `dst` darf es noch nicht geben (`AlreadyExists`, nichts wird verändert).
    ///
    /// Die Quelle ist währenddessen gegen Schreiben und Löschen gesperrt. Zurück kommen die Prüfsumme der gelesenen
    /// Bytes und der Stempel der Quelle, genommen nach dem Lesen, solange die Sperre noch gilt. Das Ziel wird vor dem
    /// Schließen auf die Platte geschrieben (FlushFileBuffers) und bekommt Erstell- und Änderungszeit der Quelle.
    /// Bei Fehler, Abbruch oder Absturz kann ein halbes `dst` liegen bleiben, das räumt der Aufrufer weg.
    fn copy_new(&self, src: &Path, dst: &Path, tick: Tick<'_>) -> Result<(Hash, FileStamp), FsError>;

    /// Prüfsumme der Bytes `offset .. offset + len` (`len = None`: bis zum Ende), am Windows-Zwischenspeicher vorbei
    /// direkt von der Platte gelesen (Regel 1). Die Datei ist währenddessen gegen Schreiben gesperrt, der Stempel
    /// wird danach genommen. Ist die Datei kürzer als der Bereich, ist das ein Fehler (`Other`).
    fn hash_uncached(
        &self,
        path: &Path,
        offset: u64,
        len: Option<u64>,
        tick: Tick<'_>,
    ) -> Result<(Hash, FileStamp), FsError>;

    /// Liest höchstens `max` Bytes vom Anfang einer Datei (über den normalen Zwischenspeicher), z. B. einen
    /// FITS-Kopf oder eine kleine Textdatei. Kürzere Dateien liefern ihren ganzen Inhalt.
    fn read_head(&self, path: &Path, max: usize) -> Result<Vec<u8>, FsError>;

    /// Benennt eine Datei auf demselben Laufwerk um, ohne je ein vorhandenes Ziel zu ersetzen (`AlreadyExists`).
    /// Kehrt erst zurück, wenn die Änderung auf der Platte steht.
    fn rename_new(&self, from: &Path, to: &Path) -> Result<(), FsError>;

    /// Löscht eine Datei endgültig (nicht in den Papierkorb). `NotFound`, wenn sie fehlt. Nur für eigene Dateien
    /// des Auftrags; Quellen löscht [`Fs::remove_if_unchanged`].
    fn remove_file(&self, path: &Path) -> Result<(), FsError>;

    /// Löscht eine Datei endgültig, aber nur, wenn ihr Stempel noch `expected` gleicht (Regel 3). Prüfen und Löschen
    /// geschehen über denselben Handle, der anderen Programmen Schreiben und Löschen verbietet, sodass dazwischen
    /// nichts passieren kann. `Ok(false)`: Stempel weicht ab, nichts gelöscht. `NotFound`, wenn sie fehlt, `InUse`,
    /// wenn ein anderes Programm sie offen hat.
    fn remove_if_unchanged(&self, path: &Path, expected: &FileStamp) -> Result<bool, FsError>;

    /// `true`, wenn beide Pfade auf dieselbe Datei oder denselben Ordner führen (gleiches Laufwerk und gleiche
    /// Datei-ID), etwa über eine Verknüpfung oder Abzweigung (Junction) im Pfad. Fehlt einer der beiden: `false`.
    fn same_file(&self, a: &Path, b: &Path) -> Result<bool, FsError>;

    /// Löscht einen leeren Ordner. Ein nicht leerer bleibt (`NotEmpty`).
    fn remove_empty_dir(&self, dir: &Path) -> Result<(), FsError>;

    /// Schreibt eine neue Textdatei (UTF-8 ohne BOM, Zeilenende wie übergeben) und bringt sie auf die Platte.
    /// `AlreadyExists`, wenn es sie gibt.
    fn write_new(&self, path: &Path, text: &str) -> Result<(), FsError>;

    /// Papierkorb des Laufwerks mit dieser Kennung.
    fn recycle_bin(&self, volume: &str) -> Result<RecycleBin, FsError>;

    /// Legt eine Datei in den Papierkorb. Würde Windows sie endgültig löschen, fragt es vorher nach (Windows-eigene
    /// Warnung); hat es sie trotzdem endgültig gelöscht, kommt [`RecycleOutcome::Destroyed`].
    fn recycle(&self, path: &Path) -> Result<RecycleOutcome, FsError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_hex_roundtrip_matches_b3sum_style() {
        let hash = Hash::of(b"abc");
        // Bekannter Wert aus der BLAKE3-Spezifikation.
        assert_eq!(hash.to_hex(), "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85");
        assert_eq!(Hash::from_hex(&hash.to_hex()), Some(hash));
        assert_eq!(Hash::from_hex(&hash.to_hex().to_uppercase()), Some(hash));
        assert_eq!(Hash::from_hex("abc"), None);
        assert_eq!(Hash::from_hex(&"g".repeat(64)), None);
    }

    #[test]
    fn file_id_text_roundtrip() {
        let stamp = FileStamp { size: 1, modified: 2, changed: 3, file_id: 0x0001_0000_0000_0000_00ab_cdef };
        assert_eq!(FileStamp::parse_file_id(&stamp.file_id_hex()), Some(stamp.file_id));
        assert_eq!(stamp.file_id_hex().len(), 32);
        assert_eq!(FileStamp::parse_file_id(""), None);
        assert_eq!(FileStamp::parse_file_id("xyz"), None);
        assert_eq!(FileStamp::parse_file_id(&"f".repeat(33)), None);
    }

    #[test]
    fn os_errors_map_to_kinds() {
        assert_eq!(kind_from_os_error(2), FsErrorKind::NotFound);
        assert_eq!(kind_from_os_error(3), FsErrorKind::NotFound);
        assert_eq!(kind_from_os_error(80), FsErrorKind::AlreadyExists);
        assert_eq!(kind_from_os_error(183), FsErrorKind::AlreadyExists);
        assert_eq!(kind_from_os_error(112), FsErrorKind::DiskFull);
        assert_eq!(kind_from_os_error(39), FsErrorKind::DiskFull);
        assert_eq!(kind_from_os_error(21), FsErrorKind::DeviceGone);
        assert_eq!(kind_from_os_error(1167), FsErrorKind::DeviceGone);
        assert_eq!(kind_from_os_error(32), FsErrorKind::InUse);
        assert_eq!(kind_from_os_error(5), FsErrorKind::AccessDenied);
        assert_eq!(kind_from_os_error(145), FsErrorKind::NotEmpty);
        assert_eq!(kind_from_os_error(1223), FsErrorKind::Cancelled);
        assert_eq!(kind_from_os_error(995), FsErrorKind::Other);
        assert_eq!(kind_from_os_error(23), FsErrorKind::Other);
    }
}
