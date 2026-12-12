// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirements 13.0 and 8.1, on the synthetic corpus
//! written to a real folder and opened as the app opens it: with no IHE-RO
//! profile, the known-good files raise no compliance warning; loaded all at
//! once, each known-bad file raises exactly its manifest finding, on the
//! tag at the finding's path; a missing Type 1 attribute's warning names
//! the attribute and its module; and with MMRO-III selected (13.1), a
//! Spatial Registration that breaks one of its rules is warned on its own
//! tag without its registration being shown.
//!
//! Each test works in a temporary folder of its own and checks that
//! nothing was written to it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sigiledit_model::tags::{Definitions, PrivateDictionaries, TagExpansion};
use sigiledit_model::{
    CheckOptions, CommandKind, Edit, ElementPath, FileId, Finding, Location, Origin, Place,
    Profile, Results, Source, StdFs, Workspace, check, tags,
};
use test_corpus::{DEFAULT_SEED, Entry, Failure, generate};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-compliance-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every file under the folder, at any depth, with its bytes.
    fn snapshot(&self) -> BTreeSet<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, out: &mut BTreeSet<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.insert((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.0, &mut out);
        out
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The corpus files whose manifest entry `keep` accepts, written under a
/// folder at their corpus paths and opened from it; with the folder, the
/// workspace and the entries opened.
fn open_corpus(test: &str, keep: impl Fn(&Entry) -> bool) -> (TempDir, Workspace, Vec<Entry>) {
    let dir = TempDir::new(test);
    let corpus = generate(DEFAULT_SEED);
    let mut entries = Vec::new();
    for (entry, file) in corpus.manifest.files.into_iter().zip(corpus.files) {
        if !keep(&entry) {
            continue;
        }
        let path = entry
            .file
            .split('/')
            .fold(dir.path().to_path_buf(), |path, part| path.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &file.bytes).unwrap();
        entries.push(entry);
    }
    let mut workspace = Workspace::new();
    let report = workspace.open(&[dir.path().to_path_buf()], &StdFs);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(report.opened, entries.len());
    (dir, workspace, entries)
}

/// The findings of the file opened from `entry`'s corpus path.
fn findings_of<'r>(
    dir: &TempDir,
    workspace: &Workspace,
    results: &'r Results,
    entry: &Entry,
) -> Vec<&'r Finding> {
    let path = entry
        .file
        .split('/')
        .fold(dir.path().to_path_buf(), |path, part| path.join(part));
    let id = workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(path.clone()))
        .unwrap_or_else(|| panic!("{} is open", entry.file))
        .id;
    results
        .findings()
        .filter(|(file, _)| *file == id)
        .map(|(_, finding)| finding)
        .collect()
}

/// The tag path of `finding` without item indices, as the manifest writes
/// it.
fn tag_path(finding: &Finding) -> Vec<String> {
    let text = |tag: u32| format!("({:04X},{:04X})", tag >> 16, tag & 0xFFFF);
    match &finding.place {
        Place::Element(path) => path.tag_path().into_iter().map(text).collect(),
        Place::Missing { target, tag } => target
            .item
            .iter()
            .flat_map(|item| item.tag_path())
            .chain([*tag])
            .map(text)
            .collect(),
    }
}

/// The check and label a validator reports for each failure of the corpus.
fn expected(failure: Failure) -> (&'static str, &'static str) {
    match failure {
        Failure::MissingType1 => ("type1", "Missing"),
        Failure::EmptyType1 => ("type1", "Empty"),
        Failure::MissingType2 => ("type2", "Missing"),
        Failure::InvalidVrValue => ("vr", "VR"),
        Failure::UnresolvedReference => ("reference", "Broken reference"),
        Failure::UnknownCharset => ("charset", "Unknown term"),
        Failure::MissingType1c => ("type1c", "Missing"),
        Failure::WrongVm => ("vm", "VM"),
        Failure::NotEnumerated => ("enumerated", "Not enumerated"),
    }
}

// @req-13.0 @integration: Known-good files raise no DICOM warnings.
#[test]
fn the_known_good_files_raise_no_warning() {
    let (dir, workspace, entries) = open_corpus("good", |entry| !entry.file.starts_with("broken/"));
    let before = dir.snapshot();
    // No IHE-RO profile: the DICOM checks only.
    let results = check(&workspace, &CheckOptions::default());
    let found: Vec<(String, &Finding)> = results
        .findings()
        .map(|(file, finding)| (workspace.get(file).unwrap().location.file_name(), finding))
        .collect();
    assert!(found.is_empty(), "{found:#?}");
    // Every file was checked, the deflated twin included.
    assert!(entries.iter().any(|entry| entry.variant == "deflated"));
    for open in workspace.files() {
        assert!(results.of_file(open.id).count() > 0, "{}", open.location);
    }
    assert_eq!(dir.snapshot(), before, "nothing is written");
}

// @req-13.0 @integration: DICOM checks are always on. Each known-bad file,
// loaded with the rest of the corpus, raises exactly one warning, for its
// fault, on the tag concerned.
#[test]
fn each_known_bad_file_raises_exactly_its_manifest_finding() {
    let (dir, workspace, entries) = open_corpus("whole", |_| true);
    let before = dir.snapshot();
    let results = check(&workspace, &CheckOptions::default());
    let mut faults = BTreeSet::new();
    for entry in &entries {
        let found = findings_of(&dir, &workspace, &results, entry);
        if !entry.file.starts_with("broken/") {
            assert!(found.is_empty(), "{}: {found:#?}", entry.file);
            continue;
        }
        assert_eq!(entry.findings.len(), 1, "{}", entry.file);
        let manifest = &entry.findings[0];
        assert_eq!(found.len(), 1, "{}: {found:#?}", entry.file);
        let finding = found[0];
        let (check, label) = expected(manifest.kind);
        let rule_check = finding.rule.as_str().split(':').nth(1).unwrap();
        assert_eq!(
            (rule_check, finding.label.as_str()),
            (check, label),
            "{}",
            entry.file
        );
        assert_eq!(tag_path(finding), manifest.path, "{}", entry.file);
        // What is wrong first, the rule's source last.
        assert!(
            !finding.message.starts_with("DICOM "),
            "{}",
            finding.message
        );
        assert!(
            finding
                .message
                .ends_with(&format!(". DICOM {}.", finding.citation)),
            "{}",
            finding.message
        );
        faults.insert(manifest.kind);
    }
    // Every fault of 13.0, and the unknown character set.
    assert_eq!(faults, Failure::ALL.into_iter().collect());
    assert_eq!(dir.snapshot(), before, "nothing is written");
}

// @req-8.1 @integration: A missing required attribute is a warning that
// names the attribute and its module.
#[test]
fn a_missing_type_1_names_the_attribute_and_its_module() {
    let (dir, workspace, entries) = open_corpus("missing-type1", |entry| {
        entry.variant == "good" && entry.file != "good/rtplan.dcm"
            || entry.file == "broken/missing_type1/rtplan.dcm"
    });
    let results = check(&workspace, &CheckOptions::default());
    let plan = entries
        .iter()
        .find(|entry| entry.file == "broken/missing_type1/rtplan.dcm")
        .unwrap();
    let found = findings_of(&dir, &workspace, &results, plan);
    assert_eq!(found.len(), 1);
    let message = &found[0].message;
    assert!(message.contains("Modality"), "{message}");
    assert!(message.contains("RT Series Module"), "{message}");
    assert!(message.contains("Type 1"), "{message}");
    assert!(matches!(
        found[0].place,
        Place::Missing {
            tag: 0x0008_0060,
            ..
        }
    ));
}

/// The open file of `entry`.
fn file_of(dir: &TempDir, workspace: &Workspace, entry: &str) -> FileId {
    let path = entry
        .split('/')
        .fold(dir.path().to_path_buf(), |path, part| path.join(part));
    workspace
        .files()
        .iter()
        .find(|open| open.location == Location::Disk(path.clone()))
        .unwrap_or_else(|| panic!("{entry} is open"))
        .id
}

/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (0070,0308) Registration Sequence.
const REGISTRATIONS: u32 = 0x0070_0308;
/// (0070,0309) Matrix Registration Sequence.
const MATRIX_REGISTRATION: u32 = 0x0070_0309;

// Scenario: MMRO-III checks REG content without displaying it
//   Given MMRO-III is selected and a REG object that breaks one of its rules
//   Then the warning appears on the REG object's tag
//   And no registration is displayed anywhere
// @req-13.1 @integration
#[test]
fn mmro_iii_warns_on_the_registrations_own_tag_without_showing_it() {
    let (dir, mut workspace, _) = open_corpus("mmro-iii", |_| true);
    let before = dir.snapshot();
    let reg = file_of(&dir, &workspace, "good/reg.dcm");
    let mmro = CheckOptions::with_profiles([Profile::MmroIii]);
    // The REG breaks MMRO-III:034 once its Patient ID is emptied, as a
    // pending edit.
    let id = "MMRO-III:034";
    let breaks = |results: &Results| -> Vec<Finding> {
        results
            .findings()
            .filter(|(file, finding)| *file == reg && finding.rule.as_str() == id)
            .map(|(_, finding)| finding.clone())
            .collect()
    };
    assert!(breaks(&check(&workspace, &mmro)).is_empty());
    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(reg, ElementPath::top(PATIENT_ID), "")],
            Source::User,
        )
        .unwrap();
    // Not selected, MMRO-III raises nothing.
    let dicom = check(&workspace, &CheckOptions::default());
    assert!(
        dicom
            .all()
            .all(|result| result.rule.origin == Origin::Dicom)
    );
    let results = check(&workspace, &mmro);
    let found = breaks(&results);
    assert_eq!(found.len(), 1, "{found:#?}");
    let finding = &found[0];
    // On the REG object's own tag.
    let file = &workspace.get(reg).unwrap().file;
    let Place::Element(path) = &finding.place else {
        panic!("{:?}", finding.place);
    };
    assert_eq!(path.tag_path(), [PATIENT_ID]);
    assert!(
        results
            .findings_at(reg, path)
            .iter()
            .any(|f| f.rule.as_str() == id)
    );
    assert!(
        finding.message.starts_with("Not met: "),
        "{}",
        finding.message
    );
    assert!(
        finding.message.contains(". IHE-RO MMRO-III · RO TF-3 § "),
        "{}",
        finding.message
    );

    // No registration is displayed: no MMRO-III finding is in or on a
    // matrix registration, and neither the warnings, the tag table's rows
    // nor the info card shows the registration's matrix.
    let matrix_registrations = file
        .body
        .get(REGISTRATIONS)
        .and_then(|e| match &e.value {
            sigiledit_dicom::Value::Sequence(s) => Some(s),
            _ => None,
        })
        .unwrap()
        .items
        .iter()
        .flat_map(|item| item.data_set.elements.iter())
        .filter(|e| e.tag == MATRIX_REGISTRATION)
        .count();
    assert_eq!(matrix_registrations, 2, "two registrations");
    let shown_matrix = |text: &str| {
        text.contains("(3006,00C6)") || text.contains("1\\0\\0\\10") || text.contains("\\-5\\")
    };
    let mmro_findings: Vec<&Finding> = results
        .findings()
        .filter(|(file, finding)| *file == reg && finding.rule.as_str().starts_with("MMRO-III:"))
        .map(|(_, finding)| finding)
        .collect();
    assert!(!mmro_findings.is_empty());
    for finding in &mmro_findings {
        let tags = tag_path(finding);
        assert!(
            !tags.contains(&"(0070,0309)".to_owned()),
            "{}: {tags:?}",
            finding.rule
        );
        assert!(!shown_matrix(&finding.message), "{}", finding.message);
    }
    let mut rows = tags::rows(file, &TagExpansion::new(), &PrivateDictionaries::new());
    tags::mark_issues(&mut rows, reg, &results);
    let flagged: Vec<_> = rows.iter().filter(|row| row.issue.is_some()).collect();
    assert!(flagged.iter().any(|row| row.tag == "(0010,0020)"));
    for row in &rows {
        assert!(!shown_matrix(&row.value), "{}: {}", row.tag, row.value);
        if let Some(issue) = &row.issue {
            assert!(!shown_matrix(&issue.tooltip), "{}", issue.tooltip);
        }
    }
    let card = tags::card(
        file,
        path,
        &PrivateDictionaries::new(),
        Definitions::bundled(),
    )
    .unwrap()
    .with_findings(&results.findings_at(reg, path))
    .with_profiles(results.options().profile_ids());
    let lines = card.compliance_lines();
    assert!(
        lines.iter().any(|line| line.contains("Patient ID")),
        "{lines:?}"
    );
    assert!(lines.iter().all(|line| !shown_matrix(line)), "{lines:?}");
    assert!(card.compliance_warns());

    // Nothing is written; the edit is only pending.
    assert_eq!(workspace.pending().len(), 1);
    assert_eq!(dir.snapshot(), before, "nothing is written");
}
