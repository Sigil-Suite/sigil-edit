// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The alias record by which the `.DS_Store` names the window's background
//! picture (`backgroundImageAlias` in the icon view's options).
//!
//! An alias (version 2) is a 150-byte fixed part, then tagged fields, each
//! a big-endian tag and length and the data padded to an even length,
//! ended by tag `-1`. The fixed part holds the volume's and the file's
//! names, their creation dates and their catalog node ids (CNIDs).
//!
//! This alias is written before the image exists, so it cannot know the
//! volume's creation date or the files' CNIDs: it gives zero for each,
//! which no real volume or file has. Finding no match by id, macOS resolves
//! the alias by the volume's name and the file's path, which the record
//! gives in every form it has a field for: the Carbon path
//! (`Sigil Edit:.background:background.tiff`), the path within the volume
//! (`/.background/background.tiff`), the mount point, and the file's,
//! folder's and volume's names. This is how a `.DS_Store` made once is
//! reused for every build of a disk image with the same volume name.

/// The alias's kind: a file.
const KIND_FILE: u16 = 0;

/// The volume's disk type: ejectable, as a mounted disk image is.
const DISK_EJECTABLE: u16 = 5;

/// The tags this writes, as macOS numbers them.
const TAG_FOLDER_NAME: u16 = 0;
const TAG_CARBON_PATH: u16 = 2;
const TAG_UNICODE_FILE_NAME: u16 = 14;
const TAG_UNICODE_VOLUME_NAME: u16 = 15;
const TAG_HIGH_RES_VOLUME_DATE: u16 = 16;
const TAG_HIGH_RES_FILE_DATE: u16 = 17;
const TAG_POSIX_PATH: u16 = 18;
const TAG_POSIX_MOUNT_POINT: u16 = 19;
const TAG_END: u16 = 0xFFFF;

/// The length of a version 2 alias's fixed part, its header included.
const FIXED_LEN: usize = 150;

/// An alias to the file `folder/file` on the volume `volume`, which macOS
/// mounts at `/Volumes/<volume>`.
pub fn to_file(volume: &str, folder: &str, file: &str) -> Result<Vec<u8>, String> {
    for (what, name) in [("volume", volume), ("folder", folder), ("file", file)] {
        if name.is_empty() || name.contains(['/', ':']) {
            return Err(format!("the {what} name '{name}' is empty or has / or :"));
        }
    }

    let mut bytes = Vec::with_capacity(512);
    bytes.extend_from_slice(&[0; 4]); // the creator application: none
    bytes.extend_from_slice(&0u16.to_be_bytes()); // the length, set at the end
    bytes.extend_from_slice(&2u16.to_be_bytes()); // the version
    bytes.extend_from_slice(&KIND_FILE.to_be_bytes());
    pascal(&mut bytes, volume, 28)?;
    bytes.extend_from_slice(&0u32.to_be_bytes()); // the volume's creation date
    bytes.extend_from_slice(b"H+"); // the file system: HFS+
    bytes.extend_from_slice(&DISK_EJECTABLE.to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes()); // the folder's CNID
    pascal(&mut bytes, file, 64)?;
    bytes.extend_from_slice(&0u32.to_be_bytes()); // the file's CNID
    bytes.extend_from_slice(&0u32.to_be_bytes()); // the file's creation date
    bytes.extend_from_slice(&[0; 8]); // the file's creator and type codes
    bytes.extend_from_slice(&(-1i16).to_be_bytes()); // levels up from the alias
    bytes.extend_from_slice(&(-1i16).to_be_bytes()); // levels down to the file
    bytes.extend_from_slice(&0u32.to_be_bytes()); // the volume's attributes
    bytes.extend_from_slice(&[0; 2]); // the file system's id
    bytes.extend_from_slice(&[0; 10]);
    debug_assert_eq!(bytes.len(), FIXED_LEN);

    tagged(&mut bytes, TAG_FOLDER_NAME, folder.as_bytes());
    tagged(&mut bytes, TAG_HIGH_RES_VOLUME_DATE, &[0; 8]);
    tagged(&mut bytes, TAG_HIGH_RES_FILE_DATE, &[0; 8]);
    tagged(
        &mut bytes,
        TAG_CARBON_PATH,
        format!("{volume}:{folder}:{file}").as_bytes(),
    );
    tagged(&mut bytes, TAG_UNICODE_FILE_NAME, &counted_utf16(file));
    tagged(&mut bytes, TAG_UNICODE_VOLUME_NAME, &counted_utf16(volume));
    tagged(
        &mut bytes,
        TAG_POSIX_PATH,
        format!("/{folder}/{file}").as_bytes(),
    );
    tagged(
        &mut bytes,
        TAG_POSIX_MOUNT_POINT,
        format!("/Volumes/{volume}").as_bytes(),
    );
    bytes.extend_from_slice(&TAG_END.to_be_bytes());
    bytes.extend_from_slice(&0u16.to_be_bytes());

    let len = u16::try_from(bytes.len()).map_err(|_| "an alias too long")?;
    bytes[4..6].copy_from_slice(&len.to_be_bytes());
    Ok(bytes)
}

/// `s` as a Pascal string (its length, then its bytes) in a field of
/// `field` bytes, padded with zeros.
fn pascal(bytes: &mut Vec<u8>, s: &str, field: usize) -> Result<(), String> {
    if s.len() >= field || !s.is_ascii() {
        return Err(format!("'{s}' is too long or not ASCII"));
    }
    bytes.push(s.len() as u8);
    bytes.extend_from_slice(s.as_bytes());
    bytes.resize(bytes.len() + field - 1 - s.len(), 0);
    Ok(())
}

/// A tagged field: the tag, the data's length, the data, and a pad byte to
/// an even length.
fn tagged(bytes: &mut Vec<u8>, tag: u16, data: &[u8]) {
    bytes.extend_from_slice(&tag.to_be_bytes());
    bytes.extend_from_slice(&(data.len() as u16).to_be_bytes());
    bytes.extend_from_slice(data);
    if data.len() % 2 == 1 {
        bytes.push(0);
    }
}

/// A Unicode name as an alias holds it: its length in UTF-16 units, then
/// the units, big-endian.
fn counted_utf16(s: &str) -> Vec<u8> {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut bytes = (units.len() as u16).to_be_bytes().to_vec();
    units
        .iter()
        .for_each(|u| bytes.extend_from_slice(&u.to_be_bytes()));
    bytes
}

/// What an alias names: its volume and its path within the volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The volume's name, from the fixed part.
    pub volume: String,
    /// The path within the volume, from the POSIX path field, without its
    /// leading `/`.
    pub path: String,
}

/// Reads the volume's name and the path within it from an alias.
pub fn read(bytes: &[u8]) -> Result<Target, String> {
    if bytes.len() < FIXED_LEN {
        return Err("an alias shorter than its fixed part".into());
    }
    let len = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let version = u16::from_be_bytes([bytes[6], bytes[7]]);
    if version != 2 || len != bytes.len() {
        return Err(format!(
            "an alias of version {version} and length {len}, in {} bytes",
            bytes.len()
        ));
    }
    let volume_len = usize::from(bytes[10]).min(27);
    let volume = String::from_utf8_lossy(&bytes[11..11 + volume_len]).into_owned();

    let mut at = FIXED_LEN;
    while at + 4 <= bytes.len() {
        let tag = u16::from_be_bytes([bytes[at], bytes[at + 1]]);
        let size = usize::from(u16::from_be_bytes([bytes[at + 2], bytes[at + 3]]));
        if tag == TAG_END {
            break;
        }
        let data = bytes
            .get(at + 4..at + 4 + size)
            .ok_or("an alias field runs past the end")?;
        if tag == TAG_POSIX_PATH {
            let path = String::from_utf8_lossy(data);
            return Ok(Target {
                volume,
                path: path.trim_start_matches('/').to_string(),
            });
        }
        at += 4 + size + size % 2;
    }
    Err("the alias has no POSIX path".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alias() -> Vec<u8> {
        to_file("Sigil Edit", ".background", "background.tiff").unwrap()
    }

    #[test]
    fn the_header_gives_the_length_and_version_2() {
        let bytes = alias();
        assert_eq!(&bytes[..4], &[0; 4]);
        assert_eq!(
            usize::from(u16::from_be_bytes([bytes[4], bytes[5]])),
            bytes.len()
        );
        assert_eq!(u16::from_be_bytes([bytes[6], bytes[7]]), 2);
        assert_eq!(bytes.len() % 2, 0, "every field is padded to even");
        assert_eq!(
            &bytes[bytes.len() - 4..],
            &[0xFF, 0xFF, 0, 0],
            "the end tag"
        );
    }

    #[test]
    fn the_fixed_part_names_the_volume_and_the_file_on_hfs_plus() {
        let bytes = alias();
        assert_eq!(bytes[10], 10);
        assert_eq!(&bytes[11..21], b"Sigil Edit");
        assert!(bytes[21..38].iter().all(|&b| b == 0), "padded to 28 bytes");
        assert_eq!(&bytes[42..44], b"H+");
        assert_eq!(&bytes[44..46], &[0, 5], "ejectable");
        assert_eq!(bytes[50], 15);
        assert_eq!(&bytes[51..66], b"background.tiff");
    }

    #[test]
    fn has_each_form_of_the_path() {
        let bytes = alias();
        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(has(b"Sigil Edit:.background:background.tiff"));
        assert!(has(b"/.background/background.tiff"));
        assert!(has(b"/Volumes/Sigil Edit"));
        assert!(has(b"\0\x0f\0b\0a\0c\0k"), "the file's Unicode name");
    }

    #[test]
    fn reads_back_the_volume_and_the_path() {
        assert_eq!(
            read(&alias()).unwrap(),
            Target {
                volume: "Sigil Edit".into(),
                path: ".background/background.tiff".into()
            }
        );
    }

    #[test]
    fn rejects_names_it_cannot_hold() {
        assert!(to_file("", ".background", "a.png").is_err());
        assert!(to_file("Sigil Edit", "a/b", "a.png").is_err());
        assert!(to_file("Sigil Edit", ".background", "a:b.png").is_err());
        assert!(to_file(&"v".repeat(28), ".background", "a.png").is_err());
        assert!(to_file("Sigil Edit", ".background", &"f".repeat(64)).is_err());
    }

    #[test]
    fn rejects_a_damaged_alias() {
        assert!(read(&[0; 10]).is_err());
        let mut bytes = alias();
        bytes.pop();
        assert!(read(&bytes).is_err(), "the length does not match");
    }
}
