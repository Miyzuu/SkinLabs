use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO, FILE_SHARE_READ};

#[derive(Debug, Eq, PartialEq)]
pub(super) struct Snapshot {
    files: [(u64, [u8; 16]); 2],
    marker: String,
    manifest: String,
}

impl Snapshot {
    pub(super) fn matches(&self, manifest: &str) -> bool {
        self.marker.lines().eq([super::RELEASE, "pt_BR", "windows"]) && self.manifest == manifest
    }
}

pub(super) fn snapshot(root: &Path) -> Option<Snapshot> {
    // Hold both files open while reading so Windows blocks writes and replacement.
    let open = |name: &str| OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(root.join(name));
    let marker_file = open("Game.ok").ok()?;
    let mut manifest_file = open("Game.manifest").ok()?;
    let files = [file_id(&marker_file)?, file_id(&manifest_file)?];

    let mut marker = String::new();
    // Read one byte beyond the longest valid marker, including CRLF after each line.
    (&marker_file).take((super::RELEASE.len() + 19) as u64).read_to_string(&mut marker).ok()?;

    let mut hasher = Sha256::new();
    io::copy(&mut manifest_file, &mut hasher).ok()?;
    Some(Snapshot { files, marker, manifest: format!("{:x}", hasher.finalize()) })
}

fn file_id(file: &File) -> Option<(u64, [u8; 16])> {
    let mut info = FILE_ID_INFO::default();
    // The handle stays open while Windows fills the correctly sized output struct.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .ok()?;
    Some((info.VolumeSerialNumber, info.FileId.Identifier))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn identity_requires_matching_release_language_platform_and_manifest() {
        let root = std::env::temp_dir().join(format!("skinlabs_reference_identity_{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let marker = root.join("Game.ok");
        let index = root.join("Game.manifest");
        let release = super::super::RELEASE;
        let valid = format!("{release}\r\npt_BR\r\nwindows\r\n");
        fs::write(&marker, &valid).unwrap();
        fs::write(&index, b"version").unwrap();
        let hash = format!("{:x}", Sha256::digest(b"version"));
        let initial = snapshot(&root).unwrap();
        assert!(initial.matches(&hash));
        assert_eq!(initial, snapshot(&root).unwrap());
        assert!(!initial.matches("wrong"));

        for invalid in [
            format!("old\npt_BR\nwindows"),
            format!("{release}\nen_US\nwindows"),
            format!("{release}\npt_BR\nmac"),
            format!("{valid}extra"),
        ] {
            fs::write(&marker, invalid).unwrap();
            assert!(!snapshot(&root).unwrap().matches(&hash));
        }
        fs::write(&marker, &valid).unwrap();
        fs::write(&index, b"changed").unwrap();
        assert!(!snapshot(&root).unwrap().matches(&hash));

        fs::rename(&index, root.join("old.manifest")).unwrap();
        assert!(snapshot(&root).is_none());
        fs::write(&index, b"version").unwrap();
        let replacement = snapshot(&root).unwrap();
        assert!(replacement.matches(&hash));
        assert_ne!(initial, replacement);
        fs::remove_dir_all(root).unwrap();
    }
}
