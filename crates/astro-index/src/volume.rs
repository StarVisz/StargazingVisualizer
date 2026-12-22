//! Laufwerke unter Windows erkennen.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct VolumeInfo {
    /// Z. B. `\\?\Volume{…}\`. Bleibt gleich, wenn sich der Buchstabe ändert.
    pub guid: String,
    /// Einhängepunkt, z. B. `D:\`.
    pub mount: PathBuf,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    /// Mechanische Festplatte? `None`, wenn Windows es nicht verrät.
    pub is_hdd: Option<bool>,
}

/// Laufwerk, auf dem der Pfad liegt. `None`, wenn es nicht erreichbar ist.
pub fn volume_of(path: &Path) -> Option<VolumeInfo> {
    imp::volume_of(path)
}

/// Aktueller Einhängepunkt (Laufwerksbuchstabe) zu einer Kennung. `None`, wenn nicht angeschlossen.
pub fn mount_of(guid: &str) -> Option<PathBuf> {
    imp::mount_of(guid)
}

/// Alle Laufwerke mit Buchstaben, die gerade einen lesbaren Datenträger haben, nach Buchstaben sortiert.
pub fn volumes() -> Vec<VolumeInfo> {
    imp::volumes()
}

#[cfg(windows)]
mod imp {
    use super::VolumeInfo;
    use std::ffi::{OsStr, OsString};
    use std::mem::{offset_of, size_of};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use windows::Win32::Foundation::{ERROR_MORE_DATA, WIN32_ERROR};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW,
        GetLogicalDrives, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
        GetVolumePathNamesForVolumeNameW, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
        STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
    };
    use windows::core::{Owned, PCWSTR};

    pub(super) fn volume_of(path: &Path) -> Option<VolumeInfo> {
        let path_wide = to_wide(path.as_os_str())?;
        if path_wide.len() > 32_768 {
            return None;
        }

        let mut mount_buf = vec![0u16; path_wide.len().max(1024) + 1];
        // SAFETY: `path_wide` ist nullterminiert, `mount_buf` ist ein gültiger Ausgabepuffer.
        unsafe {
            GetVolumePathNameW(PCWSTR::from_raw(path_wide.as_ptr()), &mut mount_buf).ok()?;
        }
        let mount_len = mount_buf.iter().position(|&unit| unit == 0)?;
        if mount_len == 0 {
            return None;
        }
        let raw_mount = PathBuf::from(OsString::from_wide(&mount_buf[..mount_len]));
        let mount = normalize_mount(&raw_mount);

        let mut guid_buf = [0u16; 64];
        // SAFETY: `mount_buf` ist nullterminiert, `guid_buf` nimmt die Volume-GUID auf.
        unsafe {
            GetVolumeNameForVolumeMountPointW(PCWSTR::from_raw(mount_buf.as_ptr()), &mut guid_buf).ok()?;
        }
        let guid_len = guid_buf.iter().position(|&unit| unit == 0)?;
        if guid_len == 0 {
            return None;
        }
        let guid = String::from_utf16_lossy(&guid_buf[..guid_len]);

        let mut label_buf = [0u16; 261];
        // SAFETY: `mount_buf` ist nullterminiert, `label_buf` ist ein gültiger Ausgabepuffer.
        let label = match unsafe {
            GetVolumeInformationW(
                PCWSTR::from_raw(mount_buf.as_ptr()),
                Some(label_buf.as_mut_slice()),
                None,
                None,
                None,
                None,
            )
        } {
            Ok(()) => wide_to_string(&label_buf),
            Err(_) => String::new(),
        };

        let mut free_bytes = 0u64;
        let mut total_bytes = 0u64;
        // SAFETY: `mount_buf` ist nullterminiert, beide Ausgabeparameter zeigen auf gültige `u64`.
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR::from_raw(mount_buf.as_ptr()),
                Some(&raw mut free_bytes),
                Some(&raw mut total_bytes),
                None,
            )
            .ok()?;
        }

        let is_hdd = query_is_hdd(&mount, &guid);

        Some(VolumeInfo { guid, mount, label, total_bytes, free_bytes, is_hdd })
    }

    pub(super) fn volumes() -> Vec<VolumeInfo> {
        // SAFETY: Die Funktion hat keine Parameter und liefert nur eine Bitmaske.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|bit| mask & (1 << bit) != 0)
            .filter_map(|bit| volume_of(Path::new(&format!("{}:\\", char::from(b'A' + bit)))))
            .collect()
    }

    pub(super) fn mount_of(guid: &str) -> Option<PathBuf> {
        if guid.is_empty() || guid.len() > 260 {
            return None;
        }
        let normalized_guid;
        let guid_str = if guid.ends_with('\\') {
            guid
        } else {
            normalized_guid = format!("{guid}\\");
            &normalized_guid
        };
        let guid_wide = to_wide(OsStr::new(guid_str))?;

        let mut buf = vec![0u16; 260];
        let mut needed = 0u32;
        // SAFETY: `guid_wide` ist nullterminiert, `buf` und `needed` sind gültig.
        let first = unsafe {
            GetVolumePathNamesForVolumeNameW(
                PCWSTR::from_raw(guid_wide.as_ptr()),
                Some(buf.as_mut_slice()),
                &raw mut needed,
            )
        };
        if let Err(err) = first {
            if WIN32_ERROR::from_error(&err) == Some(ERROR_MORE_DATA) && needed > 0 && needed <= 65_536 {
                buf = vec![0u16; needed as usize];
                // SAFETY: `buf` wurde auf die gemeldete Größe `needed` angelegt.
                unsafe {
                    GetVolumePathNamesForVolumeNameW(
                        PCWSTR::from_raw(guid_wide.as_ptr()),
                        Some(buf.as_mut_slice()),
                        &raw mut needed,
                    )
                    .ok()?;
                }
            } else {
                return None;
            }
        }

        let mut mounts = Vec::new();
        let mut rest = buf.as_slice();
        while let Some(pos) = rest.iter().position(|&unit| unit == 0) {
            if pos == 0 {
                break;
            }
            mounts.push(PathBuf::from(OsString::from_wide(&rest[..pos])));
            rest = &rest[pos + 1..];
        }

        mounts
            .iter()
            .find(|path| drive_letter(path).is_some())
            .or_else(|| mounts.first())
            .map(|path| normalize_mount(path.as_path()))
    }

    fn query_is_hdd(mount: &Path, guid: &str) -> Option<bool> {
        let device_path = if let Some(letter) = drive_letter(mount) {
            format!(r"\\.\{letter}:")
        } else if guid.starts_with(r"\\?\Volume{") {
            guid.trim_end_matches('\\').to_string()
        } else {
            return None;
        };

        let device_wide = to_wide(OsStr::new(&device_path))?;
        // SAFETY: `device_wide` ist nullterminiert; Zugriff 0 öffnet nur Metadaten ohne Adminrechte.
        let raw_handle = unsafe {
            CreateFileW(
                PCWSTR::from_raw(device_wide.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }
        .ok()?;
        // SAFETY: `raw_handle` wurde eben gültig von `CreateFileW` geliefert; `Owned` schließt ihn bei Drop.
        let handle = unsafe { Owned::new(raw_handle) };

        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut descriptor = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut bytes_returned = 0u32;

        // SAFETY: `handle` ist gültig, Eingabe- und Ausgabepuffer entsprechen den Größen der Structs.
        unsafe {
            DeviceIoControl(
                *handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&raw const query).cast()),
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some((&raw mut descriptor).cast()),
                size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
                Some(&raw mut bytes_returned),
                None,
            )
            .ok()?;
        }

        let min_bytes = offset_of!(DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty) + size_of::<u8>();
        if (bytes_returned as usize) < min_bytes {
            return None;
        }
        Some(descriptor.IncursSeekPenalty != 0)
    }

    fn to_wide(os: &OsStr) -> Option<Vec<u16>> {
        if os.is_empty() {
            return None;
        }
        let mut wide = Vec::with_capacity(os.len() + 1);
        for unit in os.encode_wide() {
            if unit == 0 {
                return None;
            }
            wide.push(unit);
        }
        wide.push(0);
        Some(wide)
    }

    fn wide_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&unit| unit == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    fn drive_letter(mount: &Path) -> Option<char> {
        let text = mount.to_str()?;
        let trimmed = text.strip_prefix(r"\\?\").unwrap_or(text);
        let mut chars = trimmed.chars();
        let letter = chars.next()?;
        if !letter.is_ascii_alphabetic() || chars.next() != Some(':') {
            return None;
        }
        match chars.next() {
            None => Some(letter.to_ascii_uppercase()),
            Some('\\') if chars.next().is_none() => Some(letter.to_ascii_uppercase()),
            _ => None,
        }
    }

    fn normalize_mount(mount: &Path) -> PathBuf {
        if let Some(letter) = drive_letter(mount) {
            PathBuf::from(format!("{letter}:\\"))
        } else {
            mount.to_path_buf()
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::VolumeInfo;
    use std::path::{Path, PathBuf};

    pub(super) fn volume_of(path: &Path) -> Option<VolumeInfo> {
        let _ = path;
        None
    }

    pub(super) fn mount_of(guid: &str) -> Option<PathBuf> {
        let _ = guid;
        None
    }

    pub(super) fn volumes() -> Vec<VolumeInfo> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn temp_dir_volume_and_mount_roundtrip() {
        let temp = std::env::temp_dir();
        let info = volume_of(&temp).expect("temp_dir muss ein Volume liefern");
        assert!(info.guid.starts_with(r"\\?\Volume{"), "unerwartete GUID: {}", info.guid);
        assert!(info.total_bytes > 0);
        assert!(info.free_bytes <= info.total_bytes);
        assert_eq!(mount_of(&info.guid), Some(info.mount.clone()));

        assert!(volumes().iter().any(|volume| volume.guid == info.guid), "das Temp-Laufwerk gehört in die Liste");

        let dir = tempfile::tempdir().expect("temporären Ordner anlegen");
        let sub_info = volume_of(dir.path()).expect("Unterordner muss dasselbe Volume liefern");
        assert_eq!(sub_info.guid, info.guid);
        assert_eq!(sub_info.mount, info.mount);
    }

    #[cfg(windows)]
    #[test]
    fn missing_drive_and_invalid_inputs_return_none() {
        let missing = (b'F'..=b'Z')
            .rev()
            .map(|letter| PathBuf::from(format!("{}:\\", letter as char)))
            .find(|root| !root.exists());
        if let Some(root) = missing {
            assert_eq!(volume_of(&root), None);
            assert_eq!(volume_of(&root.join("nicht_vorhanden")), None);
        }

        assert_eq!(volume_of(Path::new("")), None);
        assert_eq!(mount_of(""), None);
        assert_eq!(mount_of("ungueltig"), None);
        assert_eq!(mount_of(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\"), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn non_windows_returns_none() {
        assert_eq!(volume_of(&std::env::temp_dir()), None);
        assert_eq!(mount_of(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\"), None);
    }
}
