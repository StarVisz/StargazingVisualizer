//! Echtes Dateisystem unter Windows.
//!
//! Wird nur in der App benutzt und dort mit künstlichen Dateien geprüft (`werkzeuge/pruefung-archiv.mjs`). Tests in
//! diesem Crate dürfen keine echten Dateien anlegen und löschen, weil manche Virenscanner solche Testprogramme sperren.
//! Reine Hilfsfunktionen (Ausrichtung, Registry-Pfade, Umrechnungen) bekommen Unit-Tests.
//!
//! Bekannte Grenze (Befund R5): Pfade ab 260 Zeichen werden nicht durchgängig unterstützt. Die `std::fs`-Aufrufe in
//! `WinFs` setzen kein `\\?\`-Präfix, und `SHCreateItemFromParsingName` in `recycle` lehnt `\\?\`-Pfade ab. Übliche
//! Astro-Ordner liegen deutlich unter dieser Grenze.

use crate::fs::{
    DirEntry, EntryKind, FileStamp, Fs, FsError, FsErrorKind, Hash, RecycleBin, RecycleOutcome, Tick, kind_at,
    kind_from_os_error,
};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{ERROR_DIRECTORY, ERROR_SUCCESS, HANDLE, RPC_E_CHANGED_MODE, WIN32_ERROR};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FileDispositionInfo, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_BEGIN,
    FILE_FLAG_NO_BUFFERING, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_SEQUENTIAL_SCAN, FILE_GENERIC_READ, FILE_ID_INFO,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO, FILE_STORAGE_INFO,
    FileBasicInfo, FileIdInfo, FileStandardInfo, FileStorageInfo, GetDiskFreeSpaceExW, GetFileInformationByHandle,
    GetFileInformationByHandleEx, MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_EXISTING, ReadFile,
    SetFileInformationByHandle, SetFilePointerEx,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx, CoUninitialize,
    IBindCtx,
};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::{
    COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_ACCESSDENIED_READONLY,
    COPYENGINE_E_CANCELLED, COPYENGINE_E_SHARING_VIOLATION_DEST, COPYENGINE_E_SHARING_VIOLATION_SRC,
    COPYENGINE_E_USER_CANCELLED, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink, IShellItem,
    SHCreateItemFromParsingName, SHQUERYRBINFO, SHQueryRecycleBinW,
};
use windows::core::{BOOL, ComObject, HRESULT, IUnknown, Owned, PCWSTR};

/// Blockgröße beim Kopieren und Lesen. Vielfaches jeder Sektorgröße.
pub const BLOCK: usize = 8 << 20;

const MIN_SECTOR_SIZE: usize = 4096;
const EXTENDED_PATH_THRESHOLD: usize = 248;
const BYTES_PER_MIB: u64 = 1_048_576;

/// Windows-Dateisystem. Hält keinen Zustand, kann aus jedem Thread benutzt werden.
#[derive(Debug, Default, Clone, Copy)]
pub struct WinFs;

impl WinFs {
    pub fn new() -> WinFs {
        WinFs
    }
}

impl Fs for WinFs {
    fn volume_of(&self, path: &Path) -> Result<String, FsError> {
        std::fs::symlink_metadata(path).map_err(|err| FsError::from_io(&err, path))?;
        astro_index::volume::volume_of(path).map(|info| info.guid).ok_or_else(|| {
            FsError::new(
                FsErrorKind::DeviceGone,
                path,
                format!("{}: Laufwerkskennung konnte nicht ermittelt werden", path.display()),
            )
        })
    }

    fn mount_of(&self, volume: &str) -> Option<PathBuf> {
        astro_index::volume::mount_of(volume)
    }

    fn free_bytes(&self, path: &Path) -> Result<u64, FsError> {
        let wide = encode_wide_path_or_err(path)?;
        let mut free_available = 0u64;
        // SAFETY: `wide` ist nullterminiert, `free_available` ist ein gültiger Ausgabeparameter.
        let first = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR::from_raw(wide.as_ptr()),
                Some(&raw mut free_available),
                None,
                None,
            )
        };
        match first {
            Ok(()) => Ok(free_available),
            Err(err) => {
                // `GetDiskFreeSpaceExW` erwartet einen Ordner; bei einem Dateipfad den Elternordner fragen.
                if WIN32_ERROR::from_error(&err) == Some(ERROR_DIRECTORY)
                    && let Some(parent) = path.parent()
                    && let Some(parent_wide) = encode_wide_path(parent)
                {
                    // SAFETY: `parent_wide` ist nullterminiert, `free_available` ist gültig.
                    let retry = unsafe {
                        GetDiskFreeSpaceExW(
                            PCWSTR::from_raw(parent_wide.as_ptr()),
                            Some(&raw mut free_available),
                            None,
                            None,
                        )
                    };
                    if retry.is_ok() {
                        return Ok(free_available);
                    }
                }
                Err(fs_error_from_win(
                    &err,
                    path,
                    "freier Speicherplatz konnte nicht abgefragt werden",
                ))
            }
        }
    }

    fn probe(&self, path: &Path) -> Result<Option<EntryKind>, FsError> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(err) => {
                let fs_err = FsError::from_io(&err, path);
                return if fs_err.kind == FsErrorKind::NotFound {
                    Ok(None)
                } else {
                    Err(fs_err)
                };
            }
        };

        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return Ok(Some(EntryKind::Other));
        }
        if meta.is_dir() {
            return Ok(Some(EntryKind::Dir));
        }
        if !meta.is_file() {
            return Ok(Some(EntryKind::Other));
        }

        let wide = encode_wide_path_or_err(path)?;
        // SAFETY: `wide` ist nullterminiert; Handle öffnet nur Attribute ohne Reparse-Punkten zu folgen.
        let raw_handle = match unsafe {
            CreateFileW(
                PCWSTR::from_raw(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        } {
            Ok(handle) => handle,
            Err(err) => {
                let fs_err = fs_error_from_win(&err, path, "Dateiattribute konnten nicht geöffnet werden");
                return if fs_err.kind == FsErrorKind::NotFound {
                    Ok(None)
                } else {
                    Err(fs_err)
                };
            }
        };
        // SAFETY: `raw_handle` stammt direkt von `CreateFileW`; `Owned` schließt ihn bei Drop.
        let handle = unsafe { Owned::new(raw_handle) };

        let basic = read_basic_info(*handle, path)?;
        if (basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return Ok(Some(EntryKind::Other));
        }
        let standard = read_standard_info(*handle, path)?;
        if standard.Directory != 0 {
            return Ok(Some(EntryKind::Dir));
        }
        let stamp = stamp_from_parts(*handle, path, &basic, &standard)?;
        Ok(Some(EntryKind::File(stamp)))
    }

    fn list_dir(&self, dir: &Path) -> Result<Vec<DirEntry>, FsError> {
        let reader = std::fs::read_dir(dir).map_err(|err| FsError::from_io(&err, dir))?;
        let mut entries = Vec::new();
        for item in reader {
            let entry = item.map_err(|err| FsError::from_io(&err, dir))?;
            let entry_path = entry.path();
            let os_name = entry.file_name();
            let Some(name) = os_name.to_str() else {
                return Err(FsError::new(
                    FsErrorKind::Other,
                    &entry_path,
                    format!("{}: Dateiname enthält ungültiges UTF-16", entry_path.display()),
                ));
            };
            let name = name.to_owned();
            if let Some(kind) = self.probe(&entry_path)? {
                entries.push(DirEntry { name, kind });
            }
        }
        entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.name.clone()));
        Ok(entries)
    }

    fn create_dir(&self, dir: &Path) -> Result<(), FsError> {
        std::fs::create_dir(dir).map_err(|err| FsError::from_io(&err, dir))
    }

    fn copy_new(&self, src: &Path, dst: &Path, tick: Tick<'_>) -> Result<(Hash, FileStamp), FsError> {
        let mut src_file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN.0)
            .open(src)
            .map_err(|err| FsError::from_io(&err, src))?;

        let src_handle = HANDLE(src_file.as_raw_handle());
        let src_basic = read_basic_info(src_handle, src)?;
        let src_standard = read_standard_info(src_handle, src)?;
        if src_standard.Directory != 0 {
            return Err(FsError::new(
                FsErrorKind::Other,
                src,
                format!("{}: Quelle ist ein Ordner, keine Datei", src.display()),
            ));
        }
        let expected_size = u64::try_from(src_standard.EndOfFile).map_err(|_| {
            FsError::new(
                FsErrorKind::Other,
                src,
                format!("{}: negative Dateigröße ({})", src.display(), src_standard.EndOfFile),
            )
        })?;

        let mut dst_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(dst)
            .map_err(|err| FsError::from_io(&err, dst))?;

        dst_file.set_len(expected_size).map_err(|err| FsError::from_io(&err, dst))?;

        let buf_len = usize::try_from(expected_size).unwrap_or(BLOCK).clamp(MIN_SECTOR_SIZE, BLOCK);
        let mut buf = vec![0u8; buf_len];
        let mut hasher = blake3::Hasher::new();
        let mut total_read: u64 = 0;

        loop {
            let read_len = match src_file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(FsError::from_io(&err, src)),
            };
            let chunk = &buf[..read_len];
            hasher.update(chunk);
            dst_file.write_all(chunk).map_err(|err| FsError::from_io(&err, dst))?;
            total_read = total_read.checked_add(read_len as u64).ok_or_else(|| {
                FsError::new(
                    FsErrorKind::Other,
                    src,
                    format!("{}: gelesene Bytezahl läuft über", src.display()),
                )
            })?;
            if !tick(read_len as u64) {
                return Err(FsError::new(
                    FsErrorKind::Cancelled,
                    dst,
                    format!("{}: Kopieren wurde abgebrochen", dst.display()),
                ));
            }
        }

        if total_read != expected_size {
            return Err(FsError::new(
                FsErrorKind::Other,
                src,
                format!(
                    "{}: gelesene Bytes ({total_read}) weichen von der Dateigröße ({expected_size}) ab",
                    src.display()
                ),
            ));
        }

        // Zeitstempel erst nach allen Schreibvorgängen setzen, sonst überschreibt der letzte Write `LastWriteTime`.
        let dst_times = FILE_BASIC_INFO {
            CreationTime: if src_basic.CreationTime > 0 { src_basic.CreationTime } else { 0 },
            LastAccessTime: 0,
            LastWriteTime: if src_basic.LastWriteTime > 0 { src_basic.LastWriteTime } else { 0 },
            ChangeTime: 0,
            FileAttributes: 0,
        };
        if dst_times.CreationTime != 0 || dst_times.LastWriteTime != 0 {
            let dst_handle = HANDLE(dst_file.as_raw_handle());
            // SAFETY: `dst_handle` gehört zu `dst_file`; `dst_times` entspricht `FileBasicInfo`.
            unsafe {
                SetFileInformationByHandle(
                    dst_handle,
                    FileBasicInfo,
                    (&raw const dst_times).cast(),
                    size_of::<FILE_BASIC_INFO>() as u32,
                )
            }
            .map_err(|err| fs_error_from_win(&err, dst, "Zeitstempel konnten nicht gesetzt werden"))?;
        }

        dst_file.sync_all().map_err(|err| FsError::from_io(&err, dst))?;
        let stamp = stamp_from_handle(src_handle, src)?;
        drop(dst_file);
        drop(src_file);
        Ok((Hash(*hasher.finalize().as_bytes()), stamp))
    }

    fn hash_uncached(
        &self,
        path: &Path,
        offset: u64,
        len: Option<u64>,
        tick: Tick<'_>,
    ) -> Result<(Hash, FileStamp), FsError> {
        let wide = encode_wide_path_or_err(path)?;
        // SAFETY: `wide` ist nullterminiert; `FILE_FLAG_NO_BUFFERING` umgeht den Dateisystem-Cache.
        let raw_handle = unsafe {
            CreateFileW(
                PCWSTR::from_raw(wide.as_ptr()),
                FILE_GENERIC_READ.0,
                FILE_SHARE_READ,
                None,
                OPEN_EXISTING,
                FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN,
                None,
            )
        }
        .map_err(|err| fs_error_from_win(&err, path, "Datei konnte nicht ungepuffert geöffnet werden"))?;
        // SAFETY: `raw_handle` stammt direkt von `CreateFileW`; `Owned` schließt ihn bei Drop.
        let handle = unsafe { Owned::new(raw_handle) };

        let standard = read_standard_info(*handle, path)?;
        if standard.Directory != 0 {
            return Err(FsError::new(
                FsErrorKind::Other,
                path,
                format!("{}: Pfad ist ein Ordner, keine Datei", path.display()),
            ));
        }
        let file_size = u64::try_from(standard.EndOfFile).map_err(|_| {
            FsError::new(
                FsErrorKind::Other,
                path,
                format!("{}: negative Dateigröße ({})", path.display(), standard.EndOfFile),
            )
        })?;

        if offset > file_size {
            return Err(FsError::new(
                FsErrorKind::Other,
                path,
                format!(
                    "{}: Leseposition ({offset}) liegt hinter dem Dateiende ({file_size})",
                    path.display()
                ),
            ));
        }
        let target_len = match len {
            Some(requested) => {
                let end = offset.checked_add(requested).ok_or_else(|| {
                    FsError::new(
                        FsErrorKind::Other,
                        path,
                        format!("{}: Lesebereich läuft über", path.display()),
                    )
                })?;
                if end > file_size {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        path,
                        format!(
                            "{}: Lesebereich ({offset}..{end}) liegt hinter dem Dateiende ({file_size})",
                            path.display()
                        ),
                    ));
                }
                requested
            }
            None => file_size - offset,
        };

        let sector = query_sector_size(*handle);
        let window = aligned_window(offset, target_len, sector as u64).ok_or_else(|| {
            FsError::new(
                FsErrorKind::Other,
                path,
                format!("{}: Lesebereich konnte nicht auf Sektorgröße ausgerichtet werden", path.display()),
            )
        })?;

        let mut hasher = blake3::Hasher::new();

        if target_len > 0 {
            let start_i64 = i64::try_from(window.start).map_err(|_| {
                FsError::new(
                    FsErrorKind::Other,
                    path,
                    format!("{}: Leseposition außerhalb des gültigen Bereichs", path.display()),
                )
            })?;
            // SAFETY: `handle` ist gültig, `start_i64` ist auf `sector` ausgerichtet.
            unsafe { SetFilePointerEx(*handle, start_i64, None, FILE_BEGIN) }
                .map_err(|err| fs_error_from_win(&err, path, "Leseposition konnte nicht gesetzt werden"))?;

            let max_chunk = (BLOCK / sector).max(1) * sector;
            let target_chunk = usize::try_from(window.read_len).unwrap_or(max_chunk);
            let chunk_len = target_chunk.min(max_chunk).max(sector);
            let mut raw_buf = vec![0u8; chunk_len + sector];
            let align_pad = raw_buf.as_mut_ptr().align_offset(sector);
            if align_pad > sector {
                return Err(FsError::new(
                    FsErrorKind::Other,
                    path,
                    format!("{}: Lesepuffer ließ sich nicht auf {sector} Bytes ausrichten", path.display()),
                ));
            }
            let buf = &mut raw_buf[align_pad..align_pad + chunk_len];

            let sector_u64 = sector as u64;
            let mut skip = window.skip;
            let mut remaining = target_len;

            while remaining > 0 {
                let need = (skip as u64).saturating_add(remaining);
                let aligned_need = need.checked_next_multiple_of(sector_u64).unwrap_or(chunk_len as u64);
                let request_len = usize::try_from(aligned_need)
                    .unwrap_or(chunk_len)
                    .min(chunk_len)
                    .max(sector);
                let mut bytes_read = 0u32;
                // SAFETY: `handle` ist gültig; Pufferadresse und Länge sind Vielfache von `sector`.
                unsafe {
                    ReadFile(
                        *handle,
                        Some(&mut buf[..request_len]),
                        Some(&raw mut bytes_read),
                        None,
                    )
                }
                .map_err(|err| fs_error_from_win(&err, path, "ungepuffertes Lesen fehlgeschlagen"))?;

                let read_usize = bytes_read as usize;
                if read_usize == 0 {
                    return Err(FsError::new(
                        FsErrorKind::Other,
                        path,
                        format!("{}: Datei endete vorzeitig ({remaining} Bytes fehlen)", path.display()),
                    ));
                }
                if read_usize <= skip {
                    skip -= read_usize;
                    continue;
                }
                let usable = &buf[skip..read_usize];
                skip = 0;
                let take = usize::try_from(remaining).unwrap_or(usable.len()).min(usable.len());
                hasher.update(&usable[..take]);
                remaining -= take as u64;
                if !tick(take as u64) {
                    return Err(FsError::new(
                        FsErrorKind::Cancelled,
                        path,
                        format!("{}: Prüfung wurde abgebrochen", path.display()),
                    ));
                }
            }
        }

        let stamp = stamp_from_handle(*handle, path)?;
        drop(handle);
        Ok((Hash(*hasher.finalize().as_bytes()), stamp))
    }

    fn read_head(&self, path: &Path, max: usize) -> Result<Vec<u8>, FsError> {
        let file = std::fs::File::open(path).map_err(|err| FsError::from_io(&err, path))?;
        let mut head = Vec::with_capacity(max.min(1 << 20));
        file.take(u64::try_from(max).unwrap_or(u64::MAX))
            .read_to_end(&mut head)
            .map_err(|err| FsError::from_io(&err, path))?;
        Ok(head)
    }

    fn rename_new(&self, from: &Path, to: &Path) -> Result<(), FsError> {
        let from_wide = encode_wide_path_or_err(from)?;
        let to_wide = encode_wide_path_or_err(to)?;
        // SAFETY: Beide Pfade sind gültige, nullterminierte UTF-16-Strings.
        unsafe {
            MoveFileExW(
                PCWSTR::from_raw(from_wide.as_ptr()),
                PCWSTR::from_raw(to_wide.as_ptr()),
                MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|err| {
            let kind = kind_at(from, kind_from_hresult(err.code()));
            let target = if kind == FsErrorKind::AlreadyExists { to } else { from };
            FsError::new(
                kind,
                target,
                format!("{} -> {}: Umbenennen fehlgeschlagen ({err})", from.display(), to.display()),
            )
        })
    }

    fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        std::fs::remove_file(path).map_err(|err| FsError::from_io(&err, path))
    }

    fn remove_if_unchanged(&self, path: &Path, expected: &FileStamp) -> Result<bool, FsError> {
        let wide = encode_wide_path_or_err(path)?;
        // Löschrecht und Attribute, Freigabe nur Lesen: Solange der Handle offen ist, kann kein anderes Programm
        // schreiben, umbenennen oder löschen. Prüfen und Löschen sind damit eins.
        // SAFETY: `wide` ist nullterminiert; der Handle folgt keiner Verknüpfung.
        let raw_handle = unsafe {
            CreateFileW(
                PCWSTR::from_raw(wide.as_ptr()),
                (DELETE | FILE_READ_ATTRIBUTES).0,
                FILE_SHARE_READ,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .map_err(|err| fs_error_from_win(&err, path, "Datei konnte nicht zum Löschen geöffnet werden"))?;
        // SAFETY: `raw_handle` stammt direkt von `CreateFileW`; `Owned` schließt ihn bei Drop.
        let handle = unsafe { Owned::new(raw_handle) };
        let basic = read_basic_info(*handle, path)?;
        if (basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return Ok(false);
        }
        if stamp_from_handle(*handle, path)? != *expected {
            return Ok(false);
        }
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
        // SAFETY: `handle` ist gültig und mit Löschrecht geöffnet, `disposition` entspricht `FileDispositionInfo`.
        unsafe {
            SetFileInformationByHandle(
                *handle,
                FileDispositionInfo,
                (&raw const disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        }
        .map_err(|err| fs_error_from_win(&err, path, "Datei konnte nicht gelöscht werden"))?;
        // Gelöscht wird beim Schließen des letzten Handles.
        drop(handle);
        Ok(true)
    }

    fn same_file(&self, a: &Path, b: &Path) -> Result<bool, FsError> {
        let (Some(first), Some(second)) = (file_identity(a)?, file_identity(b)?) else {
            return Ok(false);
        };
        Ok(first == second)
    }

    fn remove_empty_dir(&self, dir: &Path) -> Result<(), FsError> {
        std::fs::remove_dir(dir).map_err(|err| FsError::from_io(&err, dir))
    }

    fn write_new(&self, path: &Path, text: &str) -> Result<(), FsError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(path)
            .map_err(|err| FsError::from_io(&err, path))?;
        file.write_all(text.as_bytes()).map_err(|err| FsError::from_io(&err, path))?;
        file.sync_all().map_err(|err| FsError::from_io(&err, path))?;
        Ok(())
    }

    fn recycle_bin(&self, volume: &str) -> Result<RecycleBin, FsError> {
        let volume_path = Path::new(volume);
        let guid = extract_volume_guid(volume).ok_or_else(|| {
            FsError::new(
                FsErrorKind::Other,
                volume_path,
                format!("{volume}: ungültige Laufwerkskennung für die Papierkorb-Abfrage"),
            )
        })?;
        let subkey = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{guid}");

        let max_capacity_mb = read_hkcu_dword(&subkey, "MaxCapacity").map_err(|code| {
            FsError::new(
                FsErrorKind::Other,
                volume_path,
                format!(
                    "{volume}: Papierkorb-Obergrenze (MaxCapacity) fehlt in der Registry (Fehler {})",
                    code.0
                ),
            )
        })?;
        let nuke_flag = read_hkcu_dword(&subkey, "NukeOnDelete").map_err(|code| {
            FsError::new(
                FsErrorKind::Other,
                volume_path,
                format!(
                    "{volume}: Papierkorb-Einstellung (NukeOnDelete) fehlt in der Registry (Fehler {})",
                    code.0
                ),
            )
        })?;
        let mut nuke_on_delete = nuke_flag != 0;

        // Die Richtlinie kann für den Nutzer (HKCU) oder für den ganzen Rechner (HKLM) gesetzt sein.
        // Jeder Wert ungleich 0 schaltet den Papierkorb ab.
        let policy = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
        if read_dword(HKEY_CURRENT_USER, policy, "NoRecycleFiles").is_ok_and(|value| value != 0)
            || read_dword(HKEY_LOCAL_MACHINE, policy, "NoRecycleFiles").is_ok_and(|value| value != 0)
        {
            nuke_on_delete = true;
        }

        let mount = self.mount_of(volume).ok_or_else(|| {
            FsError::new(
                FsErrorKind::DeviceGone,
                volume_path,
                format!("{volume}: Laufwerk ist nicht eingehängt"),
            )
        })?;
        let mount_wide = encode_wide_path_or_err(&mount)?;
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..SHQUERYRBINFO::default()
        };
        // SAFETY: `mount_wide` ist nullterminiert, `info.cbSize` nennt die exakte Struct-Größe.
        unsafe { SHQueryRecycleBinW(PCWSTR::from_raw(mount_wide.as_ptr()), &raw mut info) }
            .map_err(|err| fs_error_from_win(&err, &mount, "Papierkorb-Belegung konnte nicht abgefragt werden"))?;

        // Feld erst per Wert kopieren, falls `SHQUERYRBINFO` ungealigned gepackt ist.
        let raw_used = info.i64Size;
        let used_bytes = u64::try_from(raw_used).map_err(|_| {
            FsError::new(
                FsErrorKind::Other,
                &mount,
                format!("{}: negative Papierkorb-Belegung gemeldet ({raw_used})", mount.display()),
            )
        })?;

        Ok(RecycleBin {
            max_bytes: mb_to_bytes(max_capacity_mb),
            used_bytes,
            nuke_on_delete,
        })
    }

    fn recycle(&self, path: &Path) -> Result<RecycleOutcome, FsError> {
        let path_wide = encode_wide_path_or_err(path)?;
        let com = ComGuard::init(path)?;

        // Alle COM-Objekte werden am Ende dieses Blocks freigegeben, bevor `ComGuard` `CoUninitialize` ruft.
        let (perf_result, aborted, sink_state) = {
            // SAFETY: COM ist auf diesem Thread aktiv; `FileOperation` ist die Standard-CLSID für `IFileOperation`.
            let op: IFileOperation = unsafe {
                CoCreateInstance(&FileOperation, Option::<&IUnknown>::None, CLSCTX_ALL)
            }
            .map_err(|err| fs_error_from_win(&err, path, "IFileOperation konnte nicht gestartet werden"))?;

            let flags = FOF_ALLOWUNDO
                | FOFX_RECYCLEONDELETE
                | FOF_NOCONFIRMATION
                | FOF_NOERRORUI
                | FOF_SILENT
                | FOF_WANTNUKEWARNING;
            // SAFETY: `op` ist ein gültiges `IFileOperation`-Objekt.
            unsafe { op.SetOperationFlags(flags) }
                .map_err(|err| fs_error_from_win(&err, path, "Papierkorb-Optionen konnten nicht gesetzt werden"))?;

            // SAFETY: `path_wide` ist nullterminiert, COM ist aktiv.
            let item: IShellItem = unsafe {
                SHCreateItemFromParsingName(PCWSTR::from_raw(path_wide.as_ptr()), Option::<&IBindCtx>::None)
            }
            .map_err(|err| fs_error_from_win(&err, path, "Datei konnte für den Papierkorb nicht aufgelöst werden"))?;

            let sink = ComObject::new(delete_sink::DeleteSink::new());
            // SAFETY: `item` und `sink` sind gültige COM-Objekte; `IFileOperation` hält bei Bedarf eine eigene Referenz.
            unsafe { op.DeleteItem(&item, sink.as_interface::<IFileOperationProgressSink>()) }
                .map_err(|err| fs_error_from_win(&err, path, "Löschauftrag konnte nicht eingereiht werden"))?;

            // SAFETY: `op` ist vollständig konfiguriert.
            let perf_result = unsafe { op.PerformOperations() };
            // SAFETY: Abbruchstatus ist nach `PerformOperations` abfragbar.
            let aborted = unsafe { op.GetAnyOperationsAborted() }
                .map(BOOL::as_bool)
                .unwrap_or(false);
            let sink_state = sink.get().snapshot();
            (perf_result, aborted, sink_state)
        };
        drop(com);

        if aborted {
            return Err(FsError::new(
                FsErrorKind::Cancelled,
                path,
                format!("{}: Verschieben in den Papierkorb wurde abgebrochen", path.display()),
            ));
        }

        let (sink_called, hr_delete, has_newly_created) = sink_state;
        if sink_called && hr_delete.is_err() {
            return Err(fs_error_from_hresult(
                hr_delete,
                path,
                "Verschieben in den Papierkorb fehlgeschlagen",
            ));
        }

        if let Err(err) = perf_result {
            return Err(fs_error_from_win(
                &err,
                path,
                "Verschieben in den Papierkorb fehlgeschlagen",
            ));
        }

        match std::fs::symlink_metadata(path) {
            Ok(_) => {
                return Err(FsError::new(
                    FsErrorKind::Other,
                    path,
                    format!(
                        "{}: Datei liegt nach dem Papierkorb-Aufruf noch am ursprünglichen Ort",
                        path.display()
                    ),
                ));
            }
            Err(err) if FsError::from_io(&err, path).kind == FsErrorKind::NotFound => {}
            Err(err) => return Err(FsError::from_io(&err, path)),
        }

        if !sink_called {
            return Err(FsError::new(
                FsErrorKind::Other,
                path,
                format!("{}: Windows hat das Ergebnis des Papierkorb-Aufrufs nicht gemeldet", path.display()),
            ));
        }

        if !has_newly_created {
            Ok(RecycleOutcome::Destroyed)
        } else {
            Ok(RecycleOutcome::InBin)
        }
    }
}

struct ComGuard {
    uninit: bool,
}

impl ComGuard {
    fn init(path: &Path) -> Result<Self, FsError> {
        // SAFETY: Initialisiert COM nur für den aktuellen Thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr.is_ok() {
            Ok(Self { uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            // Thread nutzt bereits ein anderes COM-Apartment; dann darf kein eigenes `CoUninitialize` laufen.
            Ok(Self { uninit: false })
        } else {
            Err(fs_error_from_hresult(hr, path, "COM konnte nicht initialisiert werden"))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninit {
            // SAFETY: Gehört genau zu einem vorherigen erfolgreichen `CoInitializeEx` auf diesem Thread.
            unsafe { CoUninitialize() };
        }
    }
}

// `windows::core::implement_decl!` vermeidet `#[windows::core::implement]`, weil das Proc-Macro `::windows_core::`
// verlangt (nicht direkt in `Cargo.toml`) und `unsafe fn`-Rümpfe ohne inneren `unsafe`-Block erzeugt.
mod delete_sink {
    #![allow(dead_code)]

    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
    use windows::Win32::UI::Shell::{IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem};
    use windows::core::{HRESULT, PCWSTR, Ref, Result as WinResult};

    pub(super) struct DeleteSink {
        called: AtomicBool,
        hr_delete: AtomicI32,
        has_newly_created: AtomicBool,
    }

    impl DeleteSink {
        pub(super) fn new() -> Self {
            Self {
                called: AtomicBool::new(false),
                hr_delete: AtomicI32::new(0),
                has_newly_created: AtomicBool::new(false),
            }
        }

        pub(super) fn snapshot(&self) -> (bool, HRESULT, bool) {
            let called = self.called.load(Ordering::Acquire);
            let hr = HRESULT(self.hr_delete.load(Ordering::Acquire));
            let has_newly_created = self.has_newly_created.load(Ordering::Acquire);
            (called, hr, has_newly_created)
        }
    }

    windows::core::implement_decl! {
        impl DeleteSink as pub(super) DeleteSink_Impl: [IFileOperationProgressSink]
    }

    impl IFileOperationProgressSink_Impl for DeleteSink_Impl {
        fn StartOperations(&self) -> WinResult<()> {
            Ok(())
        }

        fn FinishOperations(&self, _hrresult: HRESULT) -> WinResult<()> {
            Ok(())
        }

        fn PreRenameItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PostRenameItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
            _hrrename: HRESULT,
            _psinewlycreated: Ref<'_, IShellItem>,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PreMoveItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            _psidestinationfolder: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PostMoveItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            _psidestinationfolder: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
            _hrmove: HRESULT,
            _psinewlycreated: Ref<'_, IShellItem>,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PreCopyItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            _psidestinationfolder: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PostCopyItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            _psidestinationfolder: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
            _hrcopy: HRESULT,
            _psinewlycreated: Ref<'_, IShellItem>,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PreDeleteItem(&self, _dwflags: u32, _psiitem: Ref<'_, IShellItem>) -> WinResult<()> {
            Ok(())
        }

        fn PostDeleteItem(
            &self,
            _dwflags: u32,
            _psiitem: Ref<'_, IShellItem>,
            hrdelete: HRESULT,
            psinewlycreated: Ref<'_, IShellItem>,
        ) -> WinResult<()> {
            self.hr_delete.store(hrdelete.0, Ordering::Relaxed);
            self.has_newly_created.store(!psinewlycreated.is_null(), Ordering::Relaxed);
            self.called.store(true, Ordering::Release);
            Ok(())
        }

        fn PreNewItem(
            &self,
            _dwflags: u32,
            _psidestinationfolder: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
        ) -> WinResult<()> {
            Ok(())
        }

        fn PostNewItem(
            &self,
            _dwflags: u32,
            _psidestinationfolder: Ref<'_, IShellItem>,
            _psznewname: &PCWSTR,
            _psztemplatename: &PCWSTR,
            _dwfileattributes: u32,
            _hrnew: HRESULT,
            _psinewitem: Ref<'_, IShellItem>,
        ) -> WinResult<()> {
            Ok(())
        }

        fn UpdateProgress(&self, _iworktotal: u32, _iworksofar: u32) -> WinResult<()> {
            Ok(())
        }

        fn ResetTimer(&self) -> WinResult<()> {
            Ok(())
        }

        fn PauseTimer(&self) -> WinResult<()> {
            Ok(())
        }

        fn ResumeTimer(&self) -> WinResult<()> {
            Ok(())
        }
    }
}

fn read_basic_info(handle: HANDLE, path: &Path) -> Result<FILE_BASIC_INFO, FsError> {
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: `handle` ist ein gültiges Datei-Handle, `info` entspricht `FileBasicInfo`.
    unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileBasicInfo,
            (&raw mut info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .map_err(|err| fs_error_from_win(&err, path, "Basis-Metadaten konnten nicht gelesen werden"))?;
    Ok(info)
}

fn read_standard_info(handle: HANDLE, path: &Path) -> Result<FILE_STANDARD_INFO, FsError> {
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: `handle` ist ein gültiges Datei-Handle, `info` entspricht `FileStandardInfo`.
    unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStandardInfo,
            (&raw mut info).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    }
    .map_err(|err| fs_error_from_win(&err, path, "Standard-Metadaten konnten nicht gelesen werden"))?;
    Ok(info)
}

fn read_file_id(handle: HANDLE, path: &Path) -> Result<u128, FsError> {
    let mut id_info = FILE_ID_INFO::default();
    // SAFETY: `handle` ist ein gültiges Datei-Handle, `id_info` entspricht `FileIdInfo`.
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut id_info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .is_ok()
    {
        return Ok(file_id_from_bytes(id_info.FileId.Identifier));
    }

    let mut fallback = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` ist gültig, `fallback` nimmt die Dateikennung für Dateisysteme ohne `FileIdInfo` auf.
    unsafe { GetFileInformationByHandle(handle, &raw mut fallback) }
        .map_err(|err| fs_error_from_win(&err, path, "Datei-ID konnte nicht gelesen werden"))?;
    Ok((u128::from(fallback.nFileIndexHigh) << 32) | u128::from(fallback.nFileIndexLow))
}

/// Laufwerksnummer und Datei-ID, nachdem Windows alle Verknüpfungen im Pfad aufgelöst hat. `None`, wenn nichts da
/// ist. Gilt auch für Ordner.
fn file_identity(path: &Path) -> Result<Option<(u64, u128)>, FsError> {
    let wide = encode_wide_path_or_err(path)?;
    // Ohne FILE_FLAG_OPEN_REPARSE_POINT: Verknüpfungen werden absichtlich verfolgt, damit Aliase auffallen.
    // SAFETY: `wide` ist nullterminiert; Zugriff nur auf Attribute, Ordner über BACKUP_SEMANTICS.
    let raw_handle = match unsafe {
        CreateFileW(
            PCWSTR::from_raw(wide.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    } {
        Ok(handle) => handle,
        Err(err) => {
            let error = fs_error_from_win(&err, path, "Datei-Kennung konnte nicht gelesen werden");
            return if error.kind == FsErrorKind::NotFound { Ok(None) } else { Err(error) };
        }
    };
    // SAFETY: `raw_handle` stammt direkt von `CreateFileW`; `Owned` schließt ihn bei Drop.
    let handle = unsafe { Owned::new(raw_handle) };
    let mut id_info = FILE_ID_INFO::default();
    // SAFETY: `handle` ist gültig, `id_info` entspricht `FileIdInfo`.
    if unsafe {
        GetFileInformationByHandleEx(*handle, FileIdInfo, (&raw mut id_info).cast(), size_of::<FILE_ID_INFO>() as u32)
    }
    .is_ok()
    {
        return Ok(Some((id_info.VolumeSerialNumber, file_id_from_bytes(id_info.FileId.Identifier))));
    }
    let mut fallback = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` ist gültig, `fallback` nimmt Laufwerksnummer und Dateikennung auf.
    unsafe { GetFileInformationByHandle(*handle, &raw mut fallback) }
        .map_err(|err| fs_error_from_win(&err, path, "Datei-Kennung konnte nicht gelesen werden"))?;
    Ok(Some((
        u64::from(fallback.dwVolumeSerialNumber),
        (u128::from(fallback.nFileIndexHigh) << 32) | u128::from(fallback.nFileIndexLow),
    )))
}

fn stamp_from_handle(handle: HANDLE, path: &Path) -> Result<FileStamp, FsError> {
    let basic = read_basic_info(handle, path)?;
    let standard = read_standard_info(handle, path)?;
    stamp_from_parts(handle, path, &basic, &standard)
}

fn stamp_from_parts(
    handle: HANDLE,
    path: &Path,
    basic: &FILE_BASIC_INFO,
    standard: &FILE_STANDARD_INFO,
) -> Result<FileStamp, FsError> {
    let size = u64::try_from(standard.EndOfFile).map_err(|_| {
        FsError::new(
            FsErrorKind::Other,
            path,
            format!("{}: negative Dateigröße ({})", path.display(), standard.EndOfFile),
        )
    })?;
    let file_id = read_file_id(handle, path)?;
    Ok(FileStamp {
        size,
        modified: basic.LastWriteTime,
        changed: basic.ChangeTime,
        file_id,
    })
}

fn query_sector_size(handle: HANDLE) -> usize {
    let mut info = FILE_STORAGE_INFO::default();
    // SAFETY: `handle` ist gültig, `info` entspricht `FileStorageInfo`.
    let res = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStorageInfo,
            (&raw mut info).cast(),
            size_of::<FILE_STORAGE_INFO>() as u32,
        )
    };
    match res {
        Ok(()) => effective_sector_size(info.PhysicalBytesPerSectorForPerformance),
        Err(_) => MIN_SECTOR_SIZE,
    }
}

fn read_hkcu_dword(subkey: &str, value_name: &str) -> Result<u32, WIN32_ERROR> {
    read_dword(HKEY_CURRENT_USER, subkey, value_name)
}

fn read_dword(root: HKEY, subkey: &str, value_name: &str) -> Result<u32, WIN32_ERROR> {
    let Some(subkey_wide) = encode_wide_str(subkey) else {
        return Err(WIN32_ERROR(87));
    };
    let Some(value_wide) = encode_wide_str(value_name) else {
        return Err(WIN32_ERROR(87));
    };
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: Beide Strings sind nullterminiert; `data` fasst genau ein `u32`, `size` nennt seine Bytegröße.
    let status = unsafe {
        RegGetValueW(
            root,
            PCWSTR::from_raw(subkey_wide.as_ptr()),
            PCWSTR::from_raw(value_wide.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&raw mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(status);
    }
    if size != size_of::<u32>() as u32 {
        return Err(WIN32_ERROR(13));
    }
    Ok(data)
}

fn fs_error_from_hresult(hr: HRESULT, path: &Path, context: &str) -> FsError {
    let kind = kind_from_hresult(hr);
    let detail = hr.message();
    let message = if detail.is_empty() {
        format!("{}: {context} ({hr})", path.display())
    } else {
        format!("{}: {context} ({detail}, {hr})", path.display())
    };
    FsError::new(kind, path, message)
}

fn fs_error_from_win(err: &windows::core::Error, path: &Path, context: &str) -> FsError {
    let kind = kind_at(path, kind_from_hresult(err.code()));
    FsError::new(kind, path, format!("{}: {context} ({err})", path.display()))
}

fn encode_wide_path_or_err(path: &Path) -> Result<Vec<u16>, FsError> {
    encode_wide_path(path).ok_or_else(|| {
        FsError::new(
            FsErrorKind::Other,
            path,
            format!("{}: ungültiger Windows-Pfad", path.display()),
        )
    })
}

fn encode_wide_str(text: &str) -> Option<Vec<u16>> {
    if text.is_empty() {
        return None;
    }
    let mut wide = Vec::with_capacity(text.len() + 1);
    for unit in text.encode_utf16() {
        if unit == 0 {
            return None;
        }
        wide.push(unit);
    }
    wide.push(0);
    Some(wide)
}

/// Kodiert einen Windows-Pfad als nullterminiertes UTF-16 und ergänzt ab 248 Zeichen `\\?\`.
fn encode_wide_path(path: &Path) -> Option<Vec<u16>> {
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.is_empty() || units.contains(&0) {
        return None;
    }

    let backslash = u16::from(b'\\');
    let slash = u16::from(b'/');
    let question = u16::from(b'?');
    let dot = u16::from(b'.');
    let colon = u16::from(b':');

    let already_prefixed = units.len() >= 4
        && units[0] == backslash
        && units[1] == backslash
        && (units[2] == question || units[2] == dot)
        && units[3] == backslash;

    if already_prefixed || units.len() < EXTENDED_PATH_THRESHOLD {
        let mut out = units;
        out.push(0);
        return Some(out);
    }

    let is_drive_path = units.len() >= 3
        && units[0] < 128
        && (units[0] as u8).is_ascii_alphabetic()
        && units[1] == colon
        && (units[2] == backslash || units[2] == slash);

    if is_drive_path {
        let mut out = Vec::with_capacity(units.len() + 5);
        out.extend_from_slice(&[backslash, backslash, question, backslash]);
        for unit in units {
            out.push(if unit == slash { backslash } else { unit });
        }
        out.push(0);
        return Some(out);
    }

    let is_unc_path = units.len() >= 2 && units[0] == backslash && units[1] == backslash;
    if is_unc_path {
        let mut out = Vec::with_capacity(units.len() + 7);
        out.extend_from_slice(&[
            backslash,
            backslash,
            question,
            backslash,
            u16::from(b'U'),
            u16::from(b'N'),
            u16::from(b'C'),
            backslash,
        ]);
        for &unit in &units[2..] {
            out.push(if unit == slash { backslash } else { unit });
        }
        out.push(0);
        return Some(out);
    }

    let mut out = units;
    out.push(0);
    Some(out)
}

/// Zieht `{…}` aus einer Windows-Volume-Kennung (`\\?\Volume{…}\`).
fn extract_volume_guid(volume: &str) -> Option<&str> {
    let prefix = volume.get(..10)?;
    if !prefix.eq_ignore_ascii_case(r"\\?\Volume") {
        return None;
    }
    let rest = &volume[10..];
    let guid = rest.strip_suffix('\\').unwrap_or(rest);
    if !guid.starts_with('{') || !guid.ends_with('}') || guid.len() <= 2 {
        return None;
    }
    let inner = &guid[1..guid.len() - 1];
    if !inner.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-') {
        return None;
    }
    Some(guid)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AlignedWindow {
    start: u64,
    skip: usize,
    read_len: u64,
}

/// Richtet einen Lesebereich `[offset, offset + len)` auf `sector` aus.
fn aligned_window(offset: u64, len: u64, sector: u64) -> Option<AlignedWindow> {
    if sector == 0 {
        return None;
    }
    let start = (offset / sector) * sector;
    let skip_u64 = offset - start;
    let skip = usize::try_from(skip_u64).ok()?;
    if len == 0 {
        return Some(AlignedWindow { start, skip, read_len: 0 });
    }
    let total = skip_u64.checked_add(len)?;
    let read_len = total.checked_next_multiple_of(sector)?;
    Some(AlignedWindow { start, skip, read_len })
}

fn effective_sector_size(reported: u32) -> usize {
    let size = reported as usize;
    if size <= MIN_SECTOR_SIZE {
        return MIN_SECTOR_SIZE;
    }
    if size.is_power_of_two() && size <= BLOCK {
        size
    } else {
        size.checked_next_power_of_two()
            .filter(|&aligned| aligned <= BLOCK)
            .unwrap_or(MIN_SECTOR_SIZE)
    }
}

fn mb_to_bytes(megabytes: u32) -> u64 {
    u64::from(megabytes) * BYTES_PER_MIB
}

/// Ordnet Win32-HRESULTs und Copy-Engine-Codes (`IFileOperation`, `sherrors.h` / `windows::Win32::UI::Shell`) zu:
/// - `0x80270027` (`COPYENGINE_E_SHARING_VIOLATION_SRC`), `0x80270028` (`…_DEST`) -> `InUse`
/// - `0x80270021` (`COPYENGINE_E_ACCESS_DENIED_SRC`), `0x80270022` (`…_DEST`), `0x8027003F` (`…_READONLY`)
///   -> `AccessDenied`
/// - `0x80270000` (`COPYENGINE_E_USER_CANCELLED`), `0x80270001` (`COPYENGINE_E_CANCELLED`) -> `Cancelled`
fn kind_from_hresult(hr: HRESULT) -> FsErrorKind {
    match hr {
        COPYENGINE_E_SHARING_VIOLATION_SRC | COPYENGINE_E_SHARING_VIOLATION_DEST => return FsErrorKind::InUse,
        COPYENGINE_E_ACCESS_DENIED_SRC
        | COPYENGINE_E_ACCESS_DENIED_DEST
        | COPYENGINE_E_ACCESSDENIED_READONLY => return FsErrorKind::AccessDenied,
        COPYENGINE_E_USER_CANCELLED | COPYENGINE_E_CANCELLED => return FsErrorKind::Cancelled,
        _ => {}
    }
    let bits = hr.0 as u32;
    if hr.is_err() && ((bits >> 16) & 0x7FF) == 7 {
        kind_from_os_error((bits & 0xFFFF) as i32)
    } else {
        FsErrorKind::Other
    }
}

fn file_id_from_bytes(bytes: [u8; 16]) -> u128 {
    u128::from_le_bytes(bytes)
}

#[cfg(test)]
fn file_id_to_bytes(id: u128) -> [u8; 16] {
    id.to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_drive_is_not_a_missing_file() {
        let letter = ('A'..='Z')
            .rev()
            .find(|letter| std::fs::symlink_metadata(format!("{letter}:\\")).is_err())
            .expect("ein freier Buchstabe");
        let path = PathBuf::from(format!("{letter}:\\Astro\\Light_1.fit"));
        let fs = WinFs::new();
        let kinds = [
            fs.probe(&path).map(drop),
            fs.list_dir(&path).map(drop),
            fs.create_dir(&path),
            fs.read_head(&path, 10).map(drop),
            fs.rename_new(&path, &path.with_extension("neu")),
            fs.remove_file(&path),
            fs.remove_empty_dir(&path),
            fs.hash_uncached(&path, 0, None, &mut |_| true).map(drop),
        ]
        .map(|result| result.expect_err("kein Laufwerk").kind);
        assert_eq!(kinds, [FsErrorKind::DeviceGone; 8], "{letter}:");
        // Auf einem vorhandenen Laufwerk bleibt es bei „fehlt“.
        let here = std::env::current_dir().expect("Ordner").join("gibt-es-nicht-4711.fit");
        assert_eq!(fs.probe(&here).expect("lesbar"), None);
    }
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    fn decode_wide(wide: &[u16]) -> String {
        assert_eq!(wide.last().copied(), Some(0));
        String::from_utf16(&wide[..wide.len() - 1]).expect("gültiges UTF-16")
    }

    #[test]
    fn volume_guid_extraction() {
        assert_eq!(
            extract_volume_guid(r"\\?\Volume{12345678-0000-0000-0000-100000000000}\"),
            Some("{12345678-0000-0000-0000-100000000000}")
        );
        assert_eq!(
            extract_volume_guid(r"\\?\Volume{12345678-0000-0000-0000-100000000000}"),
            Some("{12345678-0000-0000-0000-100000000000}")
        );
        assert_eq!(
            extract_volume_guid(r"\\?\Volume12345678-0000-0000-0000-100000000000\"),
            None
        );
        assert_eq!(extract_volume_guid(""), None);
        assert_eq!(extract_volume_guid("{12345678-0000-0000-0000-100000000000}"), None);
        assert_eq!(extract_volume_guid(r"\\?\Volume{}\"), None);
        assert_eq!(extract_volume_guid(r"D:\"), None);
    }

    #[test]
    fn sector_aligned_windows() {
        assert_eq!(
            aligned_window(0, 10, 4096),
            Some(AlignedWindow { start: 0, skip: 0, read_len: 4096 })
        );
        assert_eq!(
            aligned_window(2880, 100, 4096),
            Some(AlignedWindow { start: 0, skip: 2880, read_len: 4096 })
        );
        assert_eq!(
            aligned_window(8192, 4096, 4096),
            Some(AlignedWindow { start: 8192, skip: 0, read_len: 4096 })
        );
        assert_eq!(
            aligned_window(4095, 2, 512),
            Some(AlignedWindow { start: 3584, skip: 511, read_len: 1024 })
        );
        assert_eq!(
            aligned_window(4096, 0, 4096),
            Some(AlignedWindow { start: 4096, skip: 0, read_len: 0 })
        );
        assert_eq!(aligned_window(0, 10, 0), None);
    }

    #[test]
    fn wide_path_prefix_rules() {
        let short = r"D:\Rohdaten\Sichelnebel\lights\Light_001.fit";
        let short_wide = encode_wide_path(Path::new(short)).expect("kurzer Pfad");
        assert_eq!(decode_wide(&short_wide), short);

        let boundary_247 = format!(r"D:\{}", "a".repeat(244));
        assert_eq!(boundary_247.len(), 247);
        let wide_247 = encode_wide_path(Path::new(&boundary_247)).expect("247 Zeichen");
        assert_eq!(decode_wide(&wide_247), boundary_247);

        let boundary_248 = format!(r"D:\{}", "a".repeat(245));
        assert_eq!(boundary_248.len(), EXTENDED_PATH_THRESHOLD);
        let wide_248 = encode_wide_path(Path::new(&boundary_248)).expect("248 Zeichen");
        assert_eq!(decode_wide(&wide_248), format!(r"\\?\{boundary_248}"));

        let long = format!(r"D:\{}Light_001.fit", "ordner\\".repeat(36));
        assert!(long.len() >= EXTENDED_PATH_THRESHOLD);
        let long_wide = encode_wide_path(Path::new(&long)).expect("langer Pfad");
        assert_eq!(decode_wide(&long_wide), format!(r"\\?\{long}"));

        let prefixed = format!(r"\\?\D:\{}Light_001.fit", "ordner\\".repeat(36));
        let prefixed_wide = encode_wide_path(Path::new(&prefixed)).expect("bereits mit Präfix");
        assert_eq!(decode_wide(&prefixed_wide), prefixed);

        let with_nul = OsString::from_wide(&[u16::from(b'D'), u16::from(b':'), 0, u16::from(b'a')]);
        assert_eq!(encode_wide_path(Path::new(&with_nul)), None);
        assert_eq!(encode_wide_path(Path::new("")), None);
    }

    #[test]
    fn recycle_bin_capacity_mb_to_bytes() {
        assert_eq!(mb_to_bytes(49_741), 52_157_218_816);
        assert_eq!(mb_to_bytes(0), 0);
    }

    #[test]
    fn hresult_maps_to_error_kind() {
        assert_eq!(kind_from_hresult(HRESULT(0x8007_0020_u32 as i32)), FsErrorKind::InUse);
        assert_eq!(kind_from_hresult(HRESULT(0x8007_0005_u32 as i32)), FsErrorKind::AccessDenied);
        assert_eq!(kind_from_hresult(HRESULT(0x8007_0002_u32 as i32)), FsErrorKind::NotFound);
        assert_eq!(kind_from_hresult(HRESULT(0x8000_4005_u32 as i32)), FsErrorKind::Other);
        assert_eq!(kind_from_hresult(COPYENGINE_E_SHARING_VIOLATION_SRC), FsErrorKind::InUse);
        assert_eq!(kind_from_hresult(COPYENGINE_E_SHARING_VIOLATION_DEST), FsErrorKind::InUse);
        assert_eq!(kind_from_hresult(COPYENGINE_E_ACCESS_DENIED_SRC), FsErrorKind::AccessDenied);
        assert_eq!(kind_from_hresult(COPYENGINE_E_ACCESS_DENIED_DEST), FsErrorKind::AccessDenied);
        assert_eq!(kind_from_hresult(COPYENGINE_E_ACCESSDENIED_READONLY), FsErrorKind::AccessDenied);
        assert_eq!(kind_from_hresult(COPYENGINE_E_USER_CANCELLED), FsErrorKind::Cancelled);
        assert_eq!(kind_from_hresult(COPYENGINE_E_CANCELLED), FsErrorKind::Cancelled);
    }

    #[test]
    fn file_id_128_little_endian_roundtrip() {
        let bytes: [u8; 16] = [
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba, 0xdc, 0xfe,
        ];
        let id = file_id_from_bytes(bytes);
        assert_eq!(id, 0xfedc_ba98_7654_3210_efcd_ab89_6745_2301_u128);
        assert_eq!(file_id_to_bytes(id), bytes);
    }

    #[test]
    fn effective_sector_size_bounds() {
        assert_eq!(effective_sector_size(0), 4096);
        assert_eq!(effective_sector_size(512), 4096);
        assert_eq!(effective_sector_size(4096), 4096);
        assert_eq!(effective_sector_size(8192), 8192);
        assert_eq!(effective_sector_size(u32::MAX), 4096);
    }
}
