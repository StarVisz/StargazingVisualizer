//! Rohdaten sicher archivieren, zurückholen und aufräumen.
//!
//! Hier löscht die App zum ersten Mal Dateien. Verbindlich sind zehn Regeln, ihre Nummern
//! stehen unten in Klammern. So setzt das Crate sie um:
//!
//! - **Auftrag und Tagebuch** ([`journal`]): Jeder Auftrag steht mit allen Dateien in `index.db` (Stand 3). Jeder
//!   Schritt wird dort festgehalten, *bevor* er auf der Platte passiert, mit `synchronous = FULL` (Regel 5).
//!   Nach einem Absturz liest [`run::run_job`] den Stand und macht dort weiter, wo das Tagebuch steht.
//! - **Dateisystem hinter einer Schnittstelle** ([`fs::Fs`]): [`win::WinFs`] spricht Windows an,
//!   [`fake::FakeFs`] hält alles im Speicher und spielt Fehler ein: volle Platte, Absturz vor oder nach jeder
//!   einzelnen Operation, abgezogenes Laufwerk, veränderte Quelle, gekippte Bits. Die Tests laufen nur damit, denn
//!   manche Virenscanner sperren Testprogramme, die echte Dateien anlegen, auflisten und löschen.
//! - **Ablauf eines Verschiebens** ([`run`]): Vergleichen (gleichnamige Dateien am Ziel, Regel 4), Kopieren unter
//!   einem eigenen Zwischennamen, Zurücklesen am Windows-Zwischenspeicher vorbei und Vergleich der BLAKE3-Prüfsumme
//!   (Regel 1), Umbenennen ohne Überschreiben, Prüfsummenliste ins Archiv (Regel 7). Erst wenn *alle* Dateien geprüft
//!   sind (Regel 2), beginnt das Löschen, und jede Quelle wird direkt davor noch einmal mit ihrem Stempel verglichen
//!   (Regel 3).
//! - **Laufwerke** stehen im Tagebuch als Kennung (`\\?\Volume{…}\`), Pfade relativ dazu. Ein anderer Buchstabe
//!   verwechselt nichts, ein fehlendes Laufwerk pausiert den Auftrag (Regel 10).
//! - **Aufräumen** geht nur über den Papierkorb und nur, wenn er groß genug ist (Regel 8). Original-Stacks und
//!   doppelte Ordner werden erst angeboten, wenn ein Vergleich einen gleichen Zwilling bestätigt (Regel 9).

#[cfg(windows)]
pub mod awake;
pub mod candidates;
pub mod error;
pub mod fake;
pub mod fs;
pub mod journal;
mod lists;
pub mod manifest;
pub mod plan;
pub mod run;
#[cfg(windows)]
pub mod win;

/// Größe für Meldungen, z. B. `17,29 GB`, darunter in ganzen MB. Wie im Explorer und in der Oberfläche ist 1 GB = 1024³ Bytes.
pub fn gb_text(bytes: u64) -> String {
    if bytes < 1 << 30 {
        return format!("{} MB", bytes.div_ceil(1 << 20));
    }
    format!("{} GB", manifest::format_gb(bytes))
}

pub use error::ArchiveError;
pub use fs::{DirEntry, EntryKind, FileStamp, Fs, FsError, FsErrorKind, Hash, RecycleBin, RecycleOutcome};
pub use journal::{FileState, Job, JobFile, JobId, JobKind, JobState, JobSummary, Journal};
pub use plan::{
    AllowedRoot, ImportRequest, JobPlan, PlannedFile, PlannedTwin, RecycleItem, RecycleRequest, SortRequest,
    TransferRequest,
};
pub use run::Progress;
