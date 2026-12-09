// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The parser and the byte-faithful writer over the synthetic test corpus
//! (requirement 14.1), and over the third-party folder `corpus/third-party`
//! when it holds files: every file parses in both load modes, writes back
//! identical, and takes single-element edits that change only that element
//! and the length fields requirement 9.2 allows.
//!
//! The corpus is generated into this test's folder in the build output, never
//! into the repository.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::common::{assert_round_trip, assert_single_edit};
use sigiledit_dicom::{
    ByteOrder, DataSet, DicomFile, ElementPath, Length, LoadError, LoadMode, PathStep, Value, Vr,
    parse_bytes,
};
use test_corpus::{DEFAULT_SEED, Manifest};

const PATIENT_NAME: u32 = 0x0010_0010;

/// The VRs whose values are text, which an edit can set to plain text.
const TEXT_VRS: [&str; 17] = [
    "AE", "AS", "CS", "DA", "DS", "DT", "IS", "LO", "LT", "PN", "SH", "ST", "TM", "UC", "UI", "UR",
    "UT",
];

/// The folder the corpus is generated into, once per test run: under this
/// test's folder in the build output.
fn corpus_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("corpus");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("the old corpus is removed");
        }
        test_corpus::generate(DEFAULT_SEED)
            .write_to(&dir)
            .expect("the corpus is written");
        dir
    })
}

/// Every file under `dir`, at any depth, but README.md files, sorted. Empty
/// when `dir` does not exist.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("a folder entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|name| name != "README.md") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The generated `.dcm` files, with their paths in the corpus.
fn corpus_files() -> Vec<(String, Vec<u8>)> {
    let dir = corpus_dir();
    files_under(dir)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "dcm"))
        .map(|path| {
            let name = path
                .strip_prefix(dir)
                .unwrap()
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&path).unwrap();
            (name, bytes)
        })
        .collect()
}

/// The workspace root: this crate is `crates/sigiledit-dicom` in it.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The third-party folder, `corpus/third-party` at the workspace root, when
/// it exists. No folder outside the repository is ever read.
fn third_party_dir() -> Option<PathBuf> {
    Some(workspace_root().join("corpus").join("third-party")).filter(|dir| dir.is_dir())
}

/// Every third-party file, but the folder's README, sorted. Empty when the
/// folder is missing or holds only its README.
fn third_party_files() -> Vec<PathBuf> {
    third_party_dir()
        .map(|dir| files_under(&dir))
        .unwrap_or_default()
}

/// Whether `tag` is in a private (odd) group.
fn is_private(tag: u32) -> bool {
    !(tag >> 16).is_multiple_of(2)
}

fn is_text(vr: Vr) -> bool {
    vr.as_str().is_some_and(|vr| TEXT_VRS.contains(&vr))
}

/// Whether `element` is a non-private element holding a text value.
fn is_editable_text(element: &sigiledit_dicom::Element) -> bool {
    !is_private(element.tag) && is_text(element.vr) && matches!(element.value, Value::Bytes(_))
}

/// The first non-private SQ, at any depth, one of whose items holds a
/// non-private text element, and the path to that element.
fn first_nested_text(data_set: &DataSet, steps: &[PathStep]) -> Option<ElementPath> {
    for element in &data_set.elements {
        let Value::Sequence(sequence) = &element.value else {
            continue;
        };
        if element.vr != Vr::SQ || is_private(element.tag) {
            continue;
        }
        // A step addresses the first element with its tag.
        if data_set.get(element.tag).map(|e| e.offset) != Some(element.offset) {
            continue;
        }
        for (index, item) in sequence.items.iter().enumerate() {
            let mut inner = steps.to_vec();
            inner.push(PathStep {
                sequence: element.tag,
                item: index,
            });
            let target = item.data_set.elements.iter().find(|e| {
                is_editable_text(e) && item.data_set.get(e.tag).map(|f| f.offset) == Some(e.offset)
            });
            if let Some(target) = target {
                return Some(ElementPath::nested(inner, target.tag));
            }
            if let Some(found) = first_nested_text(&item.data_set, &inner) {
                return Some(found);
            }
        }
    }
    None
}

/// The text value an edit of the element at `path` writes.
fn new_value(file: &DicomFile, path: &ElementPath) -> Vec<u8> {
    let mut data_set = &file.body;
    for step in &path.steps {
        let Some(Value::Sequence(sequence)) = data_set.get(step.sequence).map(|e| &e.value) else {
            unreachable!("the path was found in this file");
        };
        data_set = &sequence.items[step.item].data_set;
    }
    let vr = data_set.get(path.tag).map(|e| e.vr);
    if vr == Some(Vr(*b"UI")) {
        b"2.25.42".to_vec()
    } else {
        b"EDITED".to_vec()
    }
}

/// The elements to edit, one at a time: the top-level Patient's Name, or
/// else the first top-level non-private text element, and a text element in
/// the first sequence that has one.
fn edit_targets(file: &DicomFile) -> Vec<(ElementPath, Vec<u8>)> {
    let mut paths = Vec::new();
    let top = file
        .body
        .get(PATIENT_NAME)
        .filter(|e| is_editable_text(e))
        .or_else(|| file.body.elements.iter().find(|e| is_editable_text(e)));
    if let Some(element) = top {
        paths.push(ElementPath::top(element.tag));
    }
    paths.extend(first_nested_text(&file.body, &[]));
    paths
        .into_iter()
        .map(|path| {
            let value = new_value(file, &path);
            (path, value)
        })
        .collect()
}

/// Parses `bytes` in both modes, checks the round trip and each edit.
fn check_file(name: &str, bytes: &[u8]) {
    let full = parse_bytes(bytes, LoadMode::Full).unwrap_or_else(|e| panic!("{name}: {e}"));
    parse_bytes(bytes, LoadMode::HeaderFirst)
        .unwrap_or_else(|e| panic!("{name} header-first: {e}"));
    assert_round_trip(name, bytes);
    for (path, value) in edit_targets(&full) {
        let edited = assert_single_edit(name, bytes, &path, &value);
        assert_eq!(
            edited.is_none(),
            full.transfer_syntax.deflated,
            "{name}: only a deflated file refuses an edit"
        );
    }
}

#[test]
fn every_corpus_file_parses_round_trips_and_takes_single_edits() {
    let files = corpus_files();
    let manifest = test_corpus::generate(DEFAULT_SEED).manifest;
    assert_eq!(files.len(), manifest.files.len());
    let mut edited_nested = 0;
    for (name, bytes) in &files {
        check_file(name, bytes);
        let file = parse_bytes(bytes, LoadMode::Full).unwrap();
        if edit_targets(&file).iter().any(|(p, _)| !p.steps.is_empty()) {
            edited_nested += 1;
        }
    }
    // Most files have a sequence with text in it.
    assert!(edited_nested * 2 > files.len(), "{edited_nested}");
}

fn text(data_set: &DataSet, tag: u32) -> Option<String> {
    match &data_set.get(tag)?.value {
        Value::Bytes(bytes) => Some(
            String::from_utf8_lossy(bytes)
                .trim_end_matches(['\0', ' '])
                .to_owned(),
        ),
        _ => None,
    }
}

#[test]
fn the_manifest_gives_each_file_its_identifiers() {
    let json = std::fs::read_to_string(corpus_dir().join("manifest.json")).unwrap();
    let manifest = Manifest::from_json(&json).unwrap();
    let files = corpus_files();
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    let mut listed: Vec<&str> = manifest.files.iter().map(|e| e.file.as_str()).collect();
    listed.sort();
    assert_eq!(names, listed);
    for (name, bytes) in &files {
        let entry = manifest.entry(name).unwrap();
        let file = parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
        let body = |tag| text(&file.body, tag);
        assert_eq!(file.transfer_syntax.uid, entry.transfer_syntax, "{name}");
        assert_eq!(
            text(&file.meta, 0x0002_0002).as_ref(),
            Some(&entry.sop_class_uid)
        );
        assert_eq!(
            text(&file.meta, 0x0002_0003).as_ref(),
            Some(&entry.sop_instance_uid)
        );
        assert_eq!(
            body(0x0008_0016).as_ref(),
            Some(&entry.sop_class_uid),
            "{name}"
        );
        assert_eq!(
            body(0x0008_0018).as_ref(),
            Some(&entry.sop_instance_uid),
            "{name}"
        );
        assert_eq!(
            body(0x0010_0020).as_ref(),
            Some(&entry.patient_id),
            "{name}"
        );
        assert_eq!(
            body(0x0020_000D).as_ref(),
            Some(&entry.study_instance_uid),
            "{name}"
        );
        assert_eq!(
            body(0x0020_000E).as_ref(),
            Some(&entry.series_instance_uid),
            "{name}"
        );
        assert_eq!(body(0x0020_0052), entry.frame_of_reference_uid, "{name}");
        assert_eq!(
            entry.findings.is_empty(),
            name.starts_with("good/") || name.starts_with("variants/"),
            "{name}"
        );
    }
}

/// What the corpus's files cover, gathered from the parsed files.
#[derive(Default, Debug)]
struct Coverage {
    explicit_vr: bool,
    implicit_vr: bool,
    big_endian: bool,
    deflated: bool,
    defined_sequence: bool,
    undefined_sequence: bool,
    defined_item: bool,
    undefined_item: bool,
    private_element: bool,
    encapsulated_pixel_data: bool,
    after_pixel_data: bool,
}

impl Coverage {
    fn data_set(&mut self, data_set: &DataSet) {
        for element in &data_set.elements {
            self.private_element |= element.private_creator.is_some();
            if let Value::Sequence(sequence) = &element.value {
                match sequence.delimiter_length {
                    None => self.defined_sequence = true,
                    Some(_) => self.undefined_sequence = true,
                }
                for item in &sequence.items {
                    match item.length {
                        Length::Defined(_) => self.defined_item = true,
                        Length::Undefined => self.undefined_item = true,
                    }
                    self.data_set(&item.data_set);
                }
            }
        }
    }

    fn file(&mut self, file: &DicomFile) {
        let syntax = &file.transfer_syntax;
        self.explicit_vr |= syntax.explicit_vr;
        self.implicit_vr |= !syntax.explicit_vr;
        self.big_endian |= syntax.byte_order == ByteOrder::Big;
        self.deflated |= syntax.deflated;
        self.data_set(&file.body);
        if let Some(pixel) = &file.pixel_data {
            let element = file.body.get(pixel.tag).unwrap();
            self.encapsulated_pixel_data |= matches!(element.value, Value::Encapsulated { .. });
            if let Some(offset) = pixel.offset {
                self.after_pixel_data |= file.body.elements.iter().any(|e| e.offset > offset);
            }
        }
    }
}

#[test]
fn the_corpus_covers_every_encoding_case() {
    let mut coverage = Coverage::default();
    for (_, bytes) in corpus_files() {
        coverage.file(&parse_bytes(&bytes, LoadMode::Full).unwrap());
    }
    let Coverage {
        explicit_vr,
        implicit_vr,
        big_endian,
        deflated,
        defined_sequence,
        undefined_sequence,
        defined_item,
        undefined_item,
        private_element,
        encapsulated_pixel_data,
        after_pixel_data,
    } = coverage;
    assert!(
        explicit_vr
            && implicit_vr
            && big_endian
            && deflated
            && defined_sequence
            && undefined_sequence
            && defined_item
            && undefined_item
            && private_element
            && encapsulated_pixel_data
            && after_pixel_data,
        "{coverage:?}"
    );
}

#[test]
fn every_third_party_file_round_trips() {
    for path in third_party_files() {
        let name = path.display().to_string();
        let bytes = std::fs::read(&path).unwrap();
        match parse_bytes(&bytes, LoadMode::Full) {
            Err(LoadError::Skip(reason)) => {
                // Library test sets hold files that are invalid on purpose.
                println!("skipped {name}: {reason}");
                continue;
            }
            Err(e) => panic!("{name}: {e}"),
            Ok(_) => check_file(&name, &bytes),
        }
    }
}

#[test]
fn a_missing_third_party_folder_has_no_files() {
    let missing = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-third-party-folder");
    assert!(!missing.exists());
    assert!(files_under(&missing).is_empty());
}

#[test]
fn the_third_party_folder_is_the_workspace_roots() {
    let manifest = std::fs::read_to_string(workspace_root().join("Cargo.toml")).unwrap();
    assert!(manifest.contains("[workspace]"));
    // In a checkout the folder holds at least its README; the walk leaves the
    // README out.
    if let Some(dir) = third_party_dir() {
        assert!(dir.ends_with("corpus/third-party"));
        assert!(dir.starts_with(workspace_root()));
        assert!(
            third_party_files()
                .iter()
                .all(|path| path.file_name().is_some_and(|name| name != "README.md"))
        );
    }
}
