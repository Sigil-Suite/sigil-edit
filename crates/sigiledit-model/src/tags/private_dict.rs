// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! User-supplied private dictionaries (requirement 3.4).
//!
//! A private dictionary is a CSV file with a header row naming the columns
//! `creator`, `tag`, `vr`, `vm`, `name` and `keyword`, in any order and any
//! case. Each row names one private element of one Private Creator:
//!
//! ```text
//! creator,tag,vr,vm,name,keyword
//! ACME RT 1.0,"0029,xx01",LO,1,Acme Site Name,AcmeSiteName
//! ```
//!
//! - `creator` is matched exactly, without its surrounding spaces.
//! - `tag` is `gggg,xxee` or `(gggg,xxee)`: an odd group in hex, a literal
//!   `xx` for the block, and the element's low byte in hex.
//! - `vr` is one of the VRs of PS3.5, `name` must not be empty, and `vm`
//!   and `keyword` may be.
//!
//! A file is checked whole before any of it is used: one bad row and
//! nothing is loaded. Loaded dictionaries last for the session only; nothing
//! is written to disk.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use crate::open::FileSource;

/// The columns a dictionary has.
const COLUMNS: [&str; 6] = ["creator", "tag", "vr", "vm", "name", "keyword"];

/// One private element a dictionary names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivateEntry {
    /// The Private Creator whose block it is in.
    pub creator: String,
    /// The odd group.
    pub group: u16,
    /// The element's low byte: `ee` of (gggg,xxee).
    pub element: u8,
    /// The VR.
    pub vr: String,
    /// The VM, as written; may be empty.
    pub vm: String,
    /// The name.
    pub name: String,
    /// The keyword; may be empty.
    pub keyword: String,
}

/// One dictionary file's entries, in the order written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivateDictionary {
    entries: Vec<PrivateEntry>,
}

/// Why a dictionary was not loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DictionaryError {
    /// The file could not be read.
    CouldNotRead,
    /// The file is not UTF-8 text in CSV form.
    NotCsv,
    /// The file has a header row and no entries.
    NoEntries,
    /// A row, or the header row, is not right.
    Line {
        /// The line number, from 1.
        line: u64,
        /// What is wrong with it.
        reason: String,
    },
}

impl fmt::Display for DictionaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DictionaryError::CouldNotRead => f.write_str("Could not read file"),
            DictionaryError::NotCsv => f.write_str("Not a CSV file"),
            DictionaryError::NoEntries => f.write_str("No entries"),
            DictionaryError::Line { line, reason } => write!(f, "Line {line}: {reason}"),
        }
    }
}

impl std::error::Error for DictionaryError {}

fn line_error(line: u64, reason: impl Into<String>) -> DictionaryError {
    DictionaryError::Line {
        line,
        reason: reason.into(),
    }
}

/// The group and element byte of `gggg,xxee` or `(gggg,xxee)`.
fn parse_tag(text: &str) -> Option<(u16, u8)> {
    let text = text.trim();
    let text = text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(text);
    let (group, element) = text.split_once(',')?;
    let (group, element) = (group.trim(), element.trim());
    let hex = |s: &str| s.chars().all(|c| c.is_ascii_hexdigit());
    if group.len() != 4 || !hex(group) || element.len() != 4 {
        return None;
    }
    let (block, byte) = element.split_at(2);
    if !block.eq_ignore_ascii_case("xx") || !hex(byte) {
        return None;
    }
    let group = u16::from_str_radix(group, 16).ok()?;
    let byte = u8::from_str_radix(byte, 16).ok()?;
    (group % 2 == 1).then_some((group, byte))
}

impl PrivateDictionary {
    /// Reads a dictionary from the bytes of a CSV file. Every row is checked
    /// before any is kept.
    pub fn parse(bytes: &[u8]) -> Result<Self, DictionaryError> {
        let text = std::str::from_utf8(bytes).map_err(|_| DictionaryError::NotCsv)?;
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let mut reader = csv::ReaderBuilder::new()
            .flexible(true)
            .trim(csv::Trim::All)
            .from_reader(text.as_bytes());
        let headers = reader
            .headers()
            .map_err(|_| DictionaryError::NotCsv)?
            .clone();
        let mut columns = [0; COLUMNS.len()];
        for (slot, name) in columns.iter_mut().zip(COLUMNS) {
            *slot = headers
                .iter()
                .position(|header| header.eq_ignore_ascii_case(name))
                .ok_or_else(|| line_error(1, format!("no \"{name}\" column")))?;
        }
        let [creator, tag, vr, vm, name, keyword] = columns;
        let mut entries = Vec::new();
        for record in reader.records() {
            let record = record.map_err(|_| DictionaryError::NotCsv)?;
            // Counted from the record's byte offset: after a CRLF the reader
            // places a record at the LF and does not count the line. The
            // byte at the offset is counted too, for that LF.
            let line = record.position().map_or(0, |position| {
                let end = usize::try_from(position.byte())
                    .map_or(text.len(), |at| (at + 1).min(text.len()));
                let before = &text.as_bytes()[..end];
                before.iter().filter(|&&b| b == b'\n').count() as u64 + 1
            });
            let field = |index: usize, what: &str| {
                record
                    .get(index)
                    .ok_or_else(|| line_error(line, format!("no {what}")))
            };
            let creator = field(creator, "creator")?;
            if creator.is_empty() {
                return Err(line_error(line, "no creator"));
            }
            let tag_text = field(tag, "tag")?;
            let (group, element) = parse_tag(tag_text).ok_or_else(|| {
                line_error(
                    line,
                    format!("\"{tag_text}\" is not a private tag such as 0029,xx01"),
                )
            })?;
            let vr = field(vr, "VR")?;
            if sigiledit_standard::vr::rule(vr).is_none() {
                return Err(line_error(line, format!("\"{vr}\" is not a VR")));
            }
            let name = field(name, "name")?;
            if name.is_empty() {
                return Err(line_error(line, "no name"));
            }
            entries.push(PrivateEntry {
                creator: creator.to_owned(),
                group,
                element,
                vr: vr.to_owned(),
                vm: record.get(vm).unwrap_or_default().to_owned(),
                name: name.to_owned(),
                keyword: record.get(keyword).unwrap_or_default().to_owned(),
            });
        }
        if entries.is_empty() {
            return Err(DictionaryError::NoEntries);
        }
        Ok(PrivateDictionary { entries })
    }

    /// The entries, in the order written.
    pub fn entries(&self) -> &[PrivateEntry] {
        &self.entries
    }

    /// How many entries there are.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are none. A parsed dictionary always has some.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Reads the dictionary at `path` from `fs`. A file that cannot be read
/// gives [`DictionaryError::CouldNotRead`].
pub fn load(path: &Path, fs: &dyn FileSource) -> Result<PrivateDictionary, DictionaryError> {
    let bytes = fs.read(path).map_err(|_| DictionaryError::CouldNotRead)?;
    PrivateDictionary::parse(&bytes)
}

/// The dictionaries loaded this session, as one lookup by creator, group
/// and element byte.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivateDictionaries {
    entries: HashMap<(String, u16, u8), PrivateEntry>,
}

impl PrivateDictionaries {
    /// None loaded.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds every entry of `dictionary`. An entry for an element already
    /// named replaces it: the later load wins.
    pub fn add(&mut self, dictionary: PrivateDictionary) {
        for entry in dictionary.entries {
            let key = (entry.creator.clone(), entry.group, entry.element);
            self.entries.insert(key, entry);
        }
    }

    /// The entry for the private data element `tag` of `creator`'s block.
    pub fn lookup(&self, creator: &str, tag: u32) -> Option<&PrivateEntry> {
        let group = (tag >> 16) as u16;
        let element = (tag & 0xFF) as u8;
        self.entries.get(&(creator.to_owned(), group, element))
    }

    /// How many elements are named.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether none are.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::path::PathBuf;

    use crate::open::{EntryKind, FileStamp, Source};

    const GOOD: &str = "creator,tag,vr,vm,name,keyword\n\
        ACME RT 1.0,\"0029,xx01\",LO,1,Acme Site Name,AcmeSiteName\n\
        ACME RT 1.0,\"(0029,XX10)\",SQ,1,Acme Beam Sequence,AcmeBeamSequence\n";

    fn error(csv: &str) -> String {
        PrivateDictionary::parse(csv.as_bytes())
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_good_dictionary_reads_every_row() {
        let dictionary = PrivateDictionary::parse(GOOD.as_bytes()).unwrap();
        assert_eq!(dictionary.len(), 2);
        assert_eq!(
            dictionary.entries()[1],
            PrivateEntry {
                creator: "ACME RT 1.0".to_owned(),
                group: 0x0029,
                element: 0x10,
                vr: "SQ".to_owned(),
                vm: "1".to_owned(),
                name: "Acme Beam Sequence".to_owned(),
                keyword: "AcmeBeamSequence".to_owned(),
            }
        );
    }

    #[test]
    fn columns_are_found_by_name_in_any_order_and_case() {
        let csv = "Name,VR,Tag,Creator,Keyword,VM\r\n\
            Acme Site Name, LO ,0029;xx01,  ACME RT 1.0 ,,\r\n"
            .replace(';', ",");
        // The tag holds a comma, so it must be quoted.
        assert_eq!(
            error(&csv),
            "Line 2: \"0029\" is not a private tag such as 0029,xx01"
        );
        let csv = "Name,VR,Tag,Creator,Keyword,VM\r\n\
            Acme Site Name, LO ,\"0029,xx01\",  ACME RT 1.0 ,,\r\n";
        let dictionary = PrivateDictionary::parse(csv.as_bytes()).unwrap();
        let entry = &dictionary.entries()[0];
        assert_eq!(
            (
                entry.creator.as_str(),
                entry.vr.as_str(),
                entry.keyword.as_str()
            ),
            ("ACME RT 1.0", "LO", "")
        );
    }

    #[test]
    fn each_bad_row_is_reported_with_its_line() {
        let header = "creator,tag,vr,vm,name,keyword\n";
        let ok = "ACME,\"0029,xx01\",LO,1,A,A\n";
        assert_eq!(
            error(&format!("{header}{ok}ACME,\"0028,xx01\",LO,1,B,B\n")),
            "Line 3: \"0028,xx01\" is not a private tag such as 0029,xx01"
        );
        assert_eq!(
            error(&format!("{header}{ok}ACME,\"0029,1001\",LO,1,B,B\n")),
            "Line 3: \"0029,1001\" is not a private tag such as 0029,xx01"
        );
        assert_eq!(
            error(&format!("{header}ACME,\"0029,xx01\",ZZ,1,B,B\n")),
            "Line 2: \"ZZ\" is not a VR"
        );
        assert_eq!(
            error(&format!("{header}ACME,\"0029,xx01\",LO,1,,B\n")),
            "Line 2: no name"
        );
        assert_eq!(
            error(&format!("{header},\"0029,xx01\",LO,1,B,B\n")),
            "Line 2: no creator"
        );
        assert_eq!(
            error(&format!("{header}{ok}{ok}ACME,\"0029,xx01\",LO\n")),
            "Line 4: no name"
        );
        assert_eq!(
            error("creator,tag,vr,vm,name\nACME,\"0029,xx01\",LO,1,A\n"),
            "Line 1: no \"keyword\" column"
        );
    }

    #[test]
    fn a_file_with_no_entries_or_not_text_is_refused() {
        assert_eq!(error("creator,tag,vr,vm,name,keyword\n"), "No entries");
        assert_eq!(error(""), "Line 1: no \"creator\" column");
        assert_eq!(
            PrivateDictionary::parse(b"creator\xff,tag").unwrap_err(),
            DictionaryError::NotCsv
        );
    }

    #[test]
    fn a_failed_parse_leaves_the_registry_unchanged_and_a_later_load_wins() {
        let mut dictionaries = PrivateDictionaries::new();
        dictionaries.add(PrivateDictionary::parse(GOOD.as_bytes()).unwrap());
        let before = dictionaries.clone();
        let bad = "creator,tag,vr,vm,name,keyword\n\
            ACME RT 1.0,\"0029,xx01\",LO,1,Renamed,Renamed\n\
            ACME RT 1.0,\"0029,xx02\",QQ,1,Bad,Bad\n";
        if let Ok(dictionary) = PrivateDictionary::parse(bad.as_bytes()) {
            dictionaries.add(dictionary);
        }
        assert_eq!(dictionaries, before);
        assert_eq!(
            dictionaries
                .lookup("ACME RT 1.0", 0x0029_1001)
                .unwrap()
                .name,
            "Acme Site Name"
        );

        let later = "creator,tag,vr,vm,name,keyword\n\
            ACME RT 1.0,\"0029,xx01\",SH,1,Renamed,Renamed\n";
        dictionaries.add(PrivateDictionary::parse(later.as_bytes()).unwrap());
        assert_eq!(dictionaries.len(), 2);
        let entry = dictionaries.lookup("ACME RT 1.0", 0x0029_1001).unwrap();
        assert_eq!((entry.name.as_str(), entry.vr.as_str()), ("Renamed", "SH"));
    }

    #[test]
    fn lookup_matches_the_creator_exactly_in_any_block() {
        let mut dictionaries = PrivateDictionaries::new();
        dictionaries.add(PrivateDictionary::parse(GOOD.as_bytes()).unwrap());
        // Any block of the group: (0029,1001), (0029,1101).
        assert!(dictionaries.lookup("ACME RT 1.0", 0x0029_1001).is_some());
        assert!(dictionaries.lookup("ACME RT 1.0", 0x0029_1101).is_some());
        assert!(dictionaries.lookup("acme rt 1.0", 0x0029_1001).is_none());
        assert!(dictionaries.lookup("ACME RT 1.0", 0x0029_1002).is_none());
        assert!(dictionaries.lookup("ACME RT 1.0", 0x0031_1001).is_none());
    }

    /// A file source with one file, or none.
    struct OneFile(Option<Vec<u8>>);

    impl FileSource for OneFile {
        fn kind(&self, _: &Path) -> io::Result<EntryKind> {
            Ok(EntryKind::File)
        }
        fn list(&self, _: &Path) -> io::Result<Vec<PathBuf>> {
            Ok(Vec::new())
        }
        fn read(&self, _: &Path) -> io::Result<Vec<u8>> {
            self.0
                .clone()
                .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))
        }
        fn open(&self, _: &Path) -> io::Result<Box<dyn Source>> {
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
        fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
            Ok(path.to_owned())
        }
        fn stamp(&self, path: &Path) -> io::Result<FileStamp> {
            Ok(FileStamp {
                len: self.read(path)?.len() as u64,
                modified: None,
            })
        }
    }

    #[test]
    fn load_reads_through_the_file_source() {
        let path = Path::new("/dicts/acme.csv");
        assert_eq!(
            load(path, &OneFile(Some(GOOD.as_bytes().to_vec())))
                .unwrap()
                .len(),
            2
        );
        let error = load(path, &OneFile(None)).unwrap_err();
        assert_eq!(error, DictionaryError::CouldNotRead);
        assert_eq!(error.to_string(), "Could not read file");
    }
}
