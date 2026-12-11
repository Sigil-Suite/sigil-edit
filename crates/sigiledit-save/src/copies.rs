// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How *Write copies* names what it writes (requirement 9.3): pure rules,
//! with no disk access, which [`crate::plan()`] lays the output out with.
//!
//! - [`safe_name`]: any text made into a file or folder name that is valid
//!   on Windows, macOS and Linux alike.
//! - [`NamePattern`]: the *File names* pattern, such as
//!   `{Modality}_{SOPInstanceUID}.dcm`, each `{Keyword}` replaced by the
//!   file's own value of that element, and `{Counter}` by the file's
//!   number in the write ([`COUNTER`]).
//! - [`FolderNames`]: the patient, study and series folders of the
//!   *Patient / Study / Series* layout. [`StandardFolders`] names them from
//!   the file's own values; [`DeidFolders`] names a de-identification
//!   run's from the copies' Patient ID and numbers, so no retained UID or
//!   cleaned description is in a name.
//! - [`mirror_path`]: where *Mirror source* puts a file: its path under the
//!   folders opened, and a zip entry under its archive's name.
//! - [`under_shared`]: a file's path below the deepest folder the files
//!   share, or its [`whole_path`] when they share none (files on two
//!   drives), so nothing is ever written outside the folder meant.

use std::path::{Component, Path, PathBuf, Prefix};

use sigiledit_dicom::{DicomFile, Value};
use sigiledit_model::Location;

/// The name a placeholder takes when the file has no value for it.
pub const MISSING_VALUE: &str = "unknown";
/// The name a folder takes when the file has no value for it.
pub const MISSING_FOLDER: &str = "Unknown";
/// The default *File names* pattern.
pub const DEFAULT_PATTERN: &str = "{Modality}_{SOPInstanceUID}.dcm";
/// The placeholder of a file's number in the write, from 1, six digits:
/// `{Modality}_{Counter}.dcm` names the third copy `CT_000003.dcm`.
pub const COUNTER: &str = "Counter";
/// The folder [`DeidFolders`] puts a copy with no Patient ID in.
pub const DEID_PATIENT_FOLDER: &str = "Patient";

/// The longest file name, in UTF-8 bytes, that every platform accepts.
const MAX_NAME_BYTES: usize = 255;

/// Characters that Windows refuses in a file name; `/` is the separator
/// everywhere else, and `:` the old one on macOS.
const FORBIDDEN: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Names Windows keeps for devices, whatever their case or extension.
const DEVICE_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// The value representations whose values are text, and so can name a
/// file.
const TEXT_VRS: &[&str] = &[
    "AE", "AS", "CS", "DA", "DS", "DT", "IS", "LO", "LT", "PN", "SH", "ST", "TM", "UC", "UI", "UR",
    "UT",
];

/// `text` as a file or folder name valid on Windows, macOS and Linux:
///
/// - `< > : " / \ | ? *` and control characters become `_`;
/// - trailing spaces and dots are dropped;
/// - a Windows device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`,
///   `LPT1`–`LPT9`), in any case and with or without an extension, gets a
///   leading `_`;
/// - a name longer than 255 bytes is cut, on a character boundary, keeping
///   its extension.
///
/// An empty result is `fallback`.
pub fn safe_name(text: &str, fallback: &str) -> String {
    let replaced: String = text
        .chars()
        .map(|c| {
            if c.is_control() || FORBIDDEN.contains(&c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut name = replaced.trim_end_matches([' ', '.']).to_owned();
    if name.is_empty() {
        return fallback.to_owned();
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    if DEVICE_NAMES
        .iter()
        .any(|device| device.eq_ignore_ascii_case(stem))
    {
        name.insert(0, '_');
    }
    if name.len() > MAX_NAME_BYTES {
        let extension = match name.rfind('.') {
            Some(at) if at > 0 && name.len() - at < MAX_NAME_BYTES / 2 => name[at..].to_owned(),
            _ => String::new(),
        };
        let mut cut = MAX_NAME_BYTES - extension.len();
        while !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name.truncate(cut);
        name.push_str(&extension);
    }
    name
}

/// The text of the top-level element `tag` of `file`, without its padding;
/// empty when it has none. A File Meta Information element (group 0002) is
/// read from the meta group.
pub(crate) fn element_text(file: &DicomFile, tag: u32) -> String {
    let set = if tag >> 16 == 0x0002 {
        &file.meta
    } else {
        &file.body
    };
    match set.get(tag).map(|element| &element.value) {
        Some(Value::Bytes(bytes)) => String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
        _ => String::new(),
    }
}

/// One part of a [`NamePattern`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    /// Text kept as written.
    Literal(String),
    /// The file's value of this top-level element.
    Element(u32),
    /// The file's number in the write: [`COUNTER`].
    Counter,
}

/// The *File names* pattern (9.3): literal text and `{Keyword}`
/// placeholders, each a data dictionary keyword whose value is text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamePattern {
    parts: Vec<Part>,
}

impl NamePattern {
    /// The pattern `text`, or why it cannot be used, as the dialog says it.
    pub fn parse(text: &str) -> Result<NamePattern, String> {
        if text.trim().is_empty() {
            return Err("Enter a file-name pattern.".to_owned());
        }
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            match c {
                '{' => {
                    let Some(end) = rest.find('}') else {
                        return Err("Every { in the file-name pattern needs a matching }.".into());
                    };
                    let keyword = &rest[1..end];
                    if keyword.contains('{') {
                        return Err("Every { in the file-name pattern needs a matching }.".into());
                    }
                    if !literal.is_empty() {
                        parts.push(Part::Literal(std::mem::take(&mut literal)));
                    }
                    parts.push(placeholder(keyword)?);
                    rest = &rest[end + 1..];
                }
                '}' => {
                    return Err("Every } in the file-name pattern needs a matching {.".into());
                }
                '/' | '\\' => {
                    return Err("A file name can't contain / or \\.".to_owned());
                }
                _ => {
                    literal.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        Ok(NamePattern { parts })
    }

    /// The name `file` gets as the first file of a write: see
    /// [`NamePattern::name_at`].
    pub fn name(&self, file: &DicomFile) -> String {
        self.name_at(file, 0)
    }

    /// The name `file` gets as file `index` (from 0) of a write: each
    /// placeholder replaced by the file's own value, [`MISSING_VALUE`] when
    /// it has none, `{Counter}` by `index + 1` in six digits, and the whole
    /// made safe with [`safe_name`]. A multi-valued `\` becomes `_`.
    pub fn name_at(&self, file: &DicomFile, index: usize) -> String {
        let text: String = self
            .parts
            .iter()
            .map(|part| match part {
                Part::Literal(text) => text.clone(),
                Part::Element(tag) => match element_text(file, *tag) {
                    value if value.is_empty() => MISSING_VALUE.to_owned(),
                    value => value,
                },
                Part::Counter => format!("{:06}", index + 1),
            })
            .collect();
        safe_name(&text, MISSING_VALUE)
    }
}

/// What a pattern's `{keyword}` stands for: [`COUNTER`], or the tag of a
/// data dictionary keyword; or why it cannot stand in a file name.
fn placeholder(keyword: &str) -> Result<Part, String> {
    if keyword == COUNTER {
        return Ok(Part::Counter);
    }
    let unknown = || format!("{{{keyword}}} is not a DICOM keyword.");
    let element = sigiledit_standard::element_by_keyword(keyword).ok_or_else(unknown)?;
    let unusable = || format!("{{{keyword}}} can't be used in a file name.");
    // A repeating group's tag, such as (60xx,3000), has no one value.
    let tag = sigiledit_standard::vr::parse_tag(&element.tag).ok_or_else(unusable)?;
    let text =
        !element.vr.is_empty() && element.vr.iter().all(|vr| TEXT_VRS.contains(&vr.as_str()));
    if !text {
        return Err(unusable());
    }
    Ok(Part::Element(tag))
}

/// Names the three folders of the *Patient / Study / Series* layout for a
/// file. Each name must already be safe ([`safe_name`]).
pub trait FolderNames {
    /// The patient, study and series folders of `file`.
    fn folders(&self, file: &DicomFile) -> [String; 3];
}

/// The folders named from the file's own values:
///
/// - Patient ID (0010,0020);
/// - Study Date (0008,0020) and Study Description (0008,1030);
/// - Series Number (0020,0011) and Modality (0008,0060);
///
/// the values of one folder joined by a space, an empty value left out,
/// and [`MISSING_FOLDER`] for a folder with none.
#[derive(Clone, Copy, Debug, Default)]
pub struct StandardFolders;

impl FolderNames for StandardFolders {
    fn folders(&self, file: &DicomFile) -> [String; 3] {
        let folder = |tags: &[u32]| {
            let values: Vec<String> = tags
                .iter()
                .map(|&tag| element_text(file, tag))
                .filter(|value| !value.is_empty())
                .collect();
            safe_name(&values.join(" "), MISSING_FOLDER)
        };
        [
            folder(&[0x0010_0020]),
            folder(&[0x0008_0020, 0x0008_1030]),
            folder(&[0x0020_0011, 0x0008_0060]),
        ]
    }
}

/// The folders of a de-identification run's copies (requirement 7.5), with
/// de-identified names that hold no original value:
///
/// - the patient folder: the copy's Patient ID (0010,0020), the value the
///   profile or the user gave it, or [`DEID_PATIENT_FOLDER`] when it has
///   none;
/// - the study folder: `Study n`, each Study Instance UID numbered in the
///   order it is first met among the copies given;
/// - the series folder: `Series n` and the Modality (0008,0060), each
///   Series Instance UID numbered in the order it is first met in its
///   study.
///
/// The numbers stand in for the UIDs, so a UID retained by the profile is
/// never in a name; nor is a Study Date or a description, which the
/// profile empties or removes.
#[derive(Clone, Debug, Default)]
pub struct DeidFolders {
    /// Each Study Instance UID's number.
    studies: std::collections::HashMap<String, usize>,
    /// Each study's series' numbers, by Study and Series Instance UID.
    series: std::collections::HashMap<(String, String), usize>,
}

/// (0020,000D) Study Instance UID.
const STUDY_INSTANCE_UID: u32 = 0x0020_000D;
/// (0020,000E) Series Instance UID.
const SERIES_INSTANCE_UID: u32 = 0x0020_000E;

impl DeidFolders {
    /// The folders of `copies`, numbered in their order.
    pub fn new<'a>(copies: impl IntoIterator<Item = &'a DicomFile>) -> Self {
        let mut folders = DeidFolders::default();
        let mut per_study: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for file in copies {
            let study = element_text(file, STUDY_INSTANCE_UID);
            let series = element_text(file, SERIES_INSTANCE_UID);
            let next = folders.studies.len() + 1;
            folders.studies.entry(study.clone()).or_insert(next);
            let key = (study.clone(), series);
            if let std::collections::hash_map::Entry::Vacant(entry) = folders.series.entry(key) {
                let count = per_study.entry(study).or_default();
                *count += 1;
                entry.insert(*count);
            }
        }
        folders
    }
}

impl FolderNames for DeidFolders {
    fn folders(&self, file: &DicomFile) -> [String; 3] {
        let study = element_text(file, STUDY_INSTANCE_UID);
        let series = element_text(file, SERIES_INSTANCE_UID);
        // A file not given to `new` is numbered 0, never by a value.
        let study_number = self.studies.get(&study).copied().unwrap_or(0);
        let series_number = self.series.get(&(study, series)).copied().unwrap_or(0);
        let modality = safe_name(&element_text(file, 0x0008_0060), "");
        let series_name = if modality.is_empty() {
            format!("Series {series_number}")
        } else {
            format!("Series {series_number} {modality}")
        };
        [
            safe_name(&element_text(file, 0x0010_0020), DEID_PATIENT_FOLDER),
            format!("Study {study_number}"),
            safe_name(&series_name, MISSING_FOLDER),
        ]
    }
}

/// `path` as a relative path of its own parts, for files that share no
/// folder: a drive or a network share becomes a folder (`C:\data\ct.dcm`
/// → `C/data/ct.dcm`, `\\server\share\ct.dcm` → `server/share/ct.dcm`),
/// and a root, `.` and `..` are dropped.
pub fn whole_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Prefix(prefix) => match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    out.push(safe_name(&char::from(letter).to_string(), "_"));
                }
                Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                    out.push(safe_name(&server.to_string_lossy(), "_"));
                    out.push(safe_name(&share.to_string_lossy(), "_"));
                }
                Prefix::Verbatim(name) | Prefix::DeviceNS(name) => {
                    out.push(safe_name(&name.to_string_lossy(), "_"));
                }
            },
            Component::Normal(name) => out.push(name),
            Component::RootDir | Component::CurDir | Component::ParentDir => {}
        }
    }
    out
}

/// `path` relative to `shared`, the deepest folder the files share; its
/// [`whole_path`] when they share none (`None`), or when it is not under
/// `shared`. Never an absolute path, so joined to a folder it stays there.
pub fn under_shared(path: &Path, shared: Option<&Path>) -> PathBuf {
    match shared.map(|shared| path.strip_prefix(shared)) {
        Some(Ok(rest)) => rest.to_path_buf(),
        _ => whole_path(path),
    }
}

/// Where *Mirror source* puts the file at `location`, relative to the
/// output folder: a disk file at its path under `shared`, the deepest
/// folder the files opened share; a zip entry under its archive's path
/// there, named for the archive without `.zip` (`session.zip` →
/// `session/…`). With no shared folder (`None`), each is under its
/// [`whole_path`] instead, drive and all.
///
/// An entry's path is rebuilt from its plain parts only, each made safe:
/// `.`, `..` and a root are dropped and a drive's `:` replaced, so no entry
/// can reach outside the output folder.
pub fn mirror_path(location: &Location, shared: Option<&Path>) -> PathBuf {
    let under = |path: &Path| {
        let rest = under_shared(path, shared);
        if rest.as_os_str().is_empty() {
            path.file_name().map(PathBuf::from).unwrap_or_default()
        } else {
            rest
        }
    };
    match location {
        Location::Disk(path) => under(path),
        Location::ZipEntry { archive, entry } => {
            let relative = under(archive);
            let stem = relative
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut path = relative.parent().map(Path::to_path_buf).unwrap_or_default();
            path.push(safe_name(&stem, "archive"));
            // Split on both separators and judged as text, so every platform
            // reads an entry's path alike.
            for part in entry.split(['/', '\\']) {
                if matches!(part, "" | "." | "..") {
                    continue;
                }
                path.push(safe_name(part, "_"));
            }
            path
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_disk::opened;

    #[test]
    fn each_forbidden_character_becomes_an_underscore() {
        for c in [
            '<', '>', ':', '"', '/', '\\', '|', '?', '*', '\0', '\n', '\u{7f}',
        ] {
            assert_eq!(safe_name(&format!("a{c}b"), "x"), "a_b", "{c:?}");
        }
        assert_eq!(safe_name("a/b:c*?.dcm", "x"), "a_b_c__.dcm");
        assert_eq!(safe_name("Ünïcödé 1.dcm", "x"), "Ünïcödé 1.dcm");
    }

    #[test]
    fn trailing_spaces_and_dots_are_dropped() {
        assert_eq!(safe_name("name. . ", "x"), "name");
        assert_eq!(safe_name(" lead", "x"), " lead");
        assert_eq!(safe_name("...", "x"), "x");
        assert_eq!(safe_name("..", "x"), "x");
    }

    #[test]
    fn windows_device_names_get_an_underscore() {
        for name in [
            "CON",
            "con",
            "Nul",
            "COM1",
            "lpt9",
            "aux.dcm",
            "con.tar.gz",
            "PRN .dcm",
        ] {
            assert_eq!(safe_name(name, "x"), format!("_{name}"), "{name}");
        }
        for name in ["CONSOLE", "COM10", "LPT0.dcm", "xCON"] {
            assert_eq!(safe_name(name, "x"), name, "{name}");
        }
    }

    #[test]
    fn a_long_name_is_cut_to_255_bytes_keeping_its_extension() {
        let long = format!("{}.dcm", "a".repeat(300));
        let cut = safe_name(&long, "x");
        assert_eq!(cut.len(), 255);
        assert!(cut.ends_with("a.dcm"));
        // On a character boundary: `é` is two bytes.
        let wide = format!("{}.dcm", "é".repeat(200));
        let cut = safe_name(&wide, "x");
        assert!(cut.len() <= 255, "{}", cut.len());
        assert!(cut.ends_with("é.dcm"));
        assert_eq!(safe_name(&"b".repeat(300), "x"), "b".repeat(255));
    }

    #[test]
    fn an_empty_name_is_the_fallback() {
        assert_eq!(safe_name("", "unknown"), "unknown");
        assert_eq!(safe_name("  ", "unknown"), "unknown");
    }

    /// The first CT of the small session, with `values` set as text.
    fn ct(values: &[(u32, &str)]) -> DicomFile {
        let (_, workspace) = opened();
        let mut file = workspace
            .files()
            .iter()
            .find(|open| open.location.file_name() == "ct-001.dcm")
            .unwrap()
            .file
            .clone();
        for &(tag, value) in values {
            let bytes = Value::Bytes(value.as_bytes().to_vec());
            match file.body.elements.iter_mut().find(|e| e.tag == tag) {
                Some(element) => element.value = bytes,
                None => {
                    let mut element = file.body.get(0x0008_0060).unwrap().clone();
                    element.tag = tag;
                    element.value = bytes;
                    file.body.elements.push(element);
                }
            }
        }
        file
    }

    // @req-9.3 @unit: `{Modality}_{SOPInstanceUID}.dcm` names a CT with SOP
    // Instance UID 1.2.3 `CT_1.2.3.dcm`.
    #[test]
    fn the_pattern_names_a_file_from_its_own_values() {
        let pattern = NamePattern::parse(DEFAULT_PATTERN).unwrap();
        let file = ct(&[(0x0008_0060, "CT"), (0x0008_0018, "1.2.3\0")]);
        assert_eq!(pattern.name(&file), "CT_1.2.3.dcm");
        let literal = NamePattern::parse("copy.dcm").unwrap();
        assert_eq!(literal.name(&file), "copy.dcm");
        // A File Meta Information element.
        let meta = NamePattern::parse("{MediaStorageSOPInstanceUID}").unwrap();
        assert!(!meta.name(&file).is_empty());
        assert_ne!(meta.name(&file), MISSING_VALUE);
    }

    #[test]
    fn a_missing_value_is_unknown_and_values_are_made_safe() {
        let file = ct(&[(0x0008_103E, "a/b:c*? "), (0x0008_0060, "")]);
        let pattern = NamePattern::parse("{Modality}_{SeriesDescription}.dcm").unwrap();
        assert_eq!(pattern.name(&file), "unknown_a_b_c__.dcm");
        let absent = NamePattern::parse("{PatientComments}.dcm").unwrap();
        assert_eq!(absent.name(&file), "unknown.dcm");
        let multi = ct(&[(0x0008_0008, "ORIGINAL\\PRIMARY\\AXIAL")]);
        let pattern = NamePattern::parse("{ImageType}").unwrap();
        assert_eq!(pattern.name(&multi), "ORIGINAL_PRIMARY_AXIAL");
    }

    #[test]
    fn a_pattern_that_cannot_be_used_says_why() {
        let reason = |text: &str| NamePattern::parse(text).unwrap_err();
        assert_eq!(reason(""), "Enter a file-name pattern.");
        assert_eq!(reason("  "), "Enter a file-name pattern.");
        for text in ["{Modality", "{Modality{SOPInstanceUID}"] {
            assert_eq!(
                reason(text),
                "Every { in the file-name pattern needs a matching }.",
                "{text}"
            );
        }
        assert_eq!(
            reason("Modality}.dcm"),
            "Every } in the file-name pattern needs a matching {."
        );
        assert_eq!(
            reason("{Nonsense}.dcm"),
            "{Nonsense} is not a DICOM keyword."
        );
        assert_eq!(reason("{}.dcm"), "{} is not a DICOM keyword.");
        // A repeating group, (60xx,3000), and VRs that are not text.
        for keyword in [
            "OverlayData",
            "PixelData",
            "Rows",
            "ReferencedSOPSequence",
            "FrameIncrementPointer",
        ] {
            assert_eq!(
                reason(&format!("{{{keyword}}}.dcm")),
                format!("{{{keyword}}} can't be used in a file name."),
            );
        }
        for text in ["a/{Modality}", "a\\b"] {
            assert_eq!(reason(text), "A file name can't contain / or \\.", "{text}");
        }
    }

    #[test]
    fn standard_folders_are_patient_study_and_series() {
        let file = ct(&[
            (0x0010_0020, "SE-0001"),
            (0x0008_0020, "20261203"),
            (0x0008_1030, "Pelvis: planning"),
            (0x0020_0011, "2"),
            (0x0008_0060, "CT"),
        ]);
        assert_eq!(
            StandardFolders.folders(&file),
            ["SE-0001", "20261203 Pelvis_ planning", "2 CT"]
        );
        let empty = ct(&[
            (0x0010_0020, ""),
            (0x0008_0020, ""),
            (0x0008_1030, ""),
            (0x0020_0011, ""),
            (0x0008_0060, "CT"),
        ]);
        assert_eq!(
            StandardFolders.folders(&empty),
            ["Unknown", "Unknown", "CT"]
        );
    }

    // @req-7.5 @unit: `{Counter}` is the file's number in the write, six
    // digits from 1; the other placeholders and the errors are as before.
    #[test]
    fn the_counter_placeholder_numbers_the_file() {
        let file = ct(&[(0x0008_0060, "CT"), (0x0008_0018, "1.2.3\0")]);
        let pattern = NamePattern::parse("{Modality}_{Counter}.dcm").unwrap();
        assert_eq!(pattern.name_at(&file, 0), "CT_000001.dcm");
        assert_eq!(pattern.name_at(&file, 41), "CT_000042.dcm");
        assert_eq!(pattern.name(&file), "CT_000001.dcm");
        let uid = NamePattern::parse(DEFAULT_PATTERN).unwrap();
        assert_eq!(
            uid.name_at(&file, 7),
            "CT_1.2.3.dcm",
            "no counter, no change"
        );
        assert_eq!(
            NamePattern::parse("{counter}.dcm").unwrap_err(),
            "{counter} is not a DICOM keyword."
        );
    }

    // @req-7.5 @unit: a run's folders are the new Patient ID, then studies
    // and series numbered in the order first met; no UID, date or
    // description is in a name, even a retained one.
    #[test]
    fn deid_folders_number_studies_and_series_by_order() {
        let file = |study: &str, series: &str, modality: &str| {
            ct(&[
                (0x0010_0020, "PT03"),
                (0x0020_000D, study),
                (0x0020_000E, series),
                (0x0008_0060, modality),
                (0x0008_0020, "20260101"),
                (0x0008_1030, "Pelvis"),
            ])
        };
        let files = [
            file("1.2.840.9", "1.2.840.9.1", "CT"),
            file("1.2.840.9", "1.2.840.9.2", "RTSTRUCT"),
            file("1.2.840.8", "1.2.840.8.1", "MR"),
            file("1.2.840.9", "1.2.840.9.1", "CT"),
        ];
        let folders = DeidFolders::new(&files);
        let names: Vec<[String; 3]> = files.iter().map(|f| folders.folders(f)).collect();
        assert_eq!(names[0], ["PT03", "Study 1", "Series 1 CT"]);
        assert_eq!(names[1], ["PT03", "Study 1", "Series 2 RTSTRUCT"]);
        assert_eq!(names[2], ["PT03", "Study 2", "Series 1 MR"]);
        assert_eq!(names[3], names[0]);
        for name in names.iter().flatten() {
            for value in ["1.2.840", "20260101", "Pelvis"] {
                assert!(!name.contains(value), "{name} holds {value}");
            }
        }
        // No Patient ID, no Modality.
        let bare = ct(&[(0x0010_0020, ""), (0x0008_0060, "")]);
        let folders = DeidFolders::new([&bare]);
        assert_eq!(folders.folders(&bare), ["Patient", "Study 1", "Series 1"]);
    }

    #[test]
    fn mirror_source_keeps_a_disk_files_path_under_the_shared_folder() {
        let shared = Path::new("/data").join("p1");
        let file = Location::Disk(shared.join("ct").join("ct-001.dcm"));
        assert_eq!(
            mirror_path(&file, Some(&shared)),
            Path::new("ct").join("ct-001.dcm")
        );
        // The shared folder is the file's own.
        let alone = Location::Disk(shared.join("ct-001.dcm"));
        assert_eq!(mirror_path(&alone, Some(&shared)), Path::new("ct-001.dcm"));
    }

    #[test]
    fn mirror_source_puts_a_zip_entry_under_its_archives_name_and_nowhere_else() {
        let shared = Path::new("/z").to_path_buf();
        let entry = |entry: &str| Location::ZipEntry {
            archive: shared.join("in").join("session.zip"),
            entry: entry.to_owned(),
        };
        let under = Path::new("in").join("session");
        assert_eq!(
            mirror_path(&entry("ct/ct-001.dcm"), Some(&shared)),
            under.join("ct").join("ct-001.dcm")
        );
        assert_eq!(
            mirror_path(&entry("../../etc/ct.dcm"), Some(&shared)),
            under.join("etc").join("ct.dcm")
        );
        assert_eq!(
            mirror_path(&entry("/abs/./ct.dcm"), Some(&shared)),
            under.join("abs").join("ct.dcm")
        );
        assert_eq!(
            mirror_path(&entry("C:\\win\\a:b.dcm"), Some(&shared)),
            under.join("C_").join("win").join("a_b.dcm")
        );
    }

    // @req-9.3 @unit: files that share no folder, as on two drives, are each
    // mirrored by their whole path under the output folder, never beside the
    // originals.
    #[test]
    fn with_no_shared_folder_each_file_is_mirrored_by_its_whole_path() {
        // Two relative roots share no part, as two drives do on Windows.
        let left = Location::Disk(Path::new("left").join("ct").join("ct-001.dcm"));
        assert_eq!(
            mirror_path(&left, None),
            Path::new("left").join("ct").join("ct-001.dcm")
        );
        let rooted = Location::Disk(Path::new("/").join("data").join("ct-001.dcm"));
        let mirrored = mirror_path(&rooted, None);
        assert!(mirrored.is_relative());
        assert_eq!(mirrored, Path::new("data").join("ct-001.dcm"));
        let archive = Location::ZipEntry {
            archive: Path::new("/").join("z").join("session.zip"),
            entry: "ct/ct-001.dcm".to_owned(),
        };
        assert_eq!(
            mirror_path(&archive, None),
            Path::new("z").join("session").join("ct").join("ct-001.dcm")
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_or_a_share_becomes_a_folder() {
        assert_eq!(
            whole_path(Path::new(r"C:\data\ct.dcm")),
            Path::new("C").join("data").join("ct.dcm")
        );
        assert_eq!(
            whole_path(Path::new(r"\\?\D:\data\ct.dcm")),
            Path::new("D").join("data").join("ct.dcm")
        );
        assert_eq!(
            whole_path(Path::new(r"\\?\UNC\server\share\ct.dcm")),
            Path::new("server").join("share").join("ct.dcm")
        );
    }
}
