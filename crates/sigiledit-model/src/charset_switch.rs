// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! *Switch file to UTF-8 (ISO_IR 192)* (requirement 8.5): the explicit
//! command that lets a file store text its character set cannot.
//!
//! [`Workspace::switch_to_utf8_edits`] reads every value of a VR that
//! Specific Character Set (0008,0005) governs ([`CHARSET_VRS`]), in the body
//! and in items at any depth, in the character set that governs it: the
//! nearest (0008,0005) of its own data set or one enclosing it, the
//! top-level one last. It writes each again in UTF-8 and sets every
//! (0008,0005) to `ISO_IR 192`, adding the top-level one when the file has
//! none. Text reads the same afterwards, as any text can be written in
//! UTF-8. Values whose bytes would not change (plain ASCII) are left alone,
//! as are elements of other VRs, values stored as UN, and the File Meta
//! Information.
//!
//! Nothing is guessed: when a value does not read in its character set, or
//! a (0008,0005) is not a Defined Term, the switch is refused with a
//! [`SwitchError`] naming the element, and nothing changes.
//!
//! [`Workspace::switch_to_utf8`] applies the edits as one
//! [`CommandKind::SwitchToUtf8`] command: one entry in pending changes, one
//! undo. Nothing is written to disk.

use std::fmt;

use sigiledit_dicom::{
    DataSet, DicomFile, Element, ElementPath, HeaderForm, Length, PathStep, Value, Vr,
};
use sigiledit_standard::SpecificCharacterSet;
use sigiledit_standard::charset::{CharsetError, DecodeError, ISO_IR_192, utf8};

use crate::commands::{ApplyError, Command, CommandKind, Edit, Source, element_label};
use crate::validate::{CHARSET_VRS, charset_label};
use crate::workspace::{FileId, Workspace};

/// (0008,0005) Specific Character Set.
const SPECIFIC_CHARACTER_SET: u32 = 0x0008_0005;

/// Why a file was not switched to UTF-8. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwitchError {
    /// The file is not open.
    FileNotOpen(FileId),
    /// Its (0008,0005) is already `ISO_IR 192`.
    AlreadyUtf8,
    /// Its body is deflated, and is not edited.
    Deflated,
    /// A (0008,0005) is not a Defined Term, so the text it governs cannot be
    /// read with certainty.
    UnknownCharacterSet {
        /// Where it is.
        path: ElementPath,
        /// It, named as pending changes names elements.
        label: String,
        /// Why it cannot be used.
        error: CharsetError,
    },
    /// A text value does not read in the character set that governs it.
    Unreadable {
        /// Where it is.
        path: ElementPath,
        /// It, named as pending changes names elements: *Beam Name [beam
        /// 1]*.
        label: String,
        /// The character set, as [`charset_label`] names it.
        charset: String,
        /// Where its bytes stop reading.
        error: DecodeError,
    },
    /// A text value to re-encode is not the first element with its tag in
    /// its data set, or is inside one that is not, so no edit can address
    /// it.
    NotAddressable {
        /// It, named as pending changes names elements.
        label: String,
    },
    /// The file was loaded header-first and has bytes after Pixel Data,
    /// which were not read: text there could not be switched with the rest.
    NotAllLoaded,
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for SwitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SwitchError::FileNotOpen(file) => write!(f, "File {} is not open", file.0),
            SwitchError::AlreadyUtf8 => write!(f, "The file is already in UTF-8 ({ISO_IR_192})"),
            SwitchError::Deflated => {
                f.write_str("A file with a deflated transfer syntax cannot be edited")
            }
            SwitchError::UnknownCharacterSet { label, error, .. } => {
                write!(f, "{label} can't be used: {error}")
            }
            SwitchError::Unreadable {
                label,
                charset,
                error,
                ..
            } => write!(f, "{label} can't be read in {charset}: {error}"),
            SwitchError::NotAddressable { label } => write!(
                f,
                "{label} repeats a tag in its data set, so it can't be addressed"
            ),
            SwitchError::NotAllLoaded => f.write_str(
                "The file has data after Pixel Data that was not loaded, so its text can't all \
                 be switched",
            ),
            SwitchError::Apply(error) => write!(f, "The command was refused: {error}"),
        }
    }
}

impl std::error::Error for SwitchError {}

/// The (0008,0005) value of `data_set`, padding trimmed, when it has one
/// held as a value.
fn declared(data_set: &DataSet) -> Option<String> {
    let Value::Bytes(bytes) = &data_set.get(SPECIFIC_CHARACTER_SET)?.value else {
        return None;
    };
    // The terms are plain ASCII.
    Some(
        String::from_utf8_lossy(bytes)
            .trim_matches(|c| c == '\0' || c == ' ')
            .to_owned(),
    )
}

/// Whether `file` was loaded header-first and its source goes on after its
/// top-level Pixel Data, or may: elements there are not in the model.
fn not_all_loaded(file: &DicomFile) -> bool {
    if file.mode != sigiledit_dicom::LoadMode::HeaderFirst {
        return false;
    }
    let Some(info) = &file.pixel_data else {
        return false;
    };
    let length = match info.length {
        Length::Defined(n) => Some(u64::from(n)),
        Length::Undefined => info.scanned_length,
    };
    match (info.offset, length) {
        (Some(offset), Some(length)) => file.source_len > offset + length,
        _ => true,
    }
}

/// The walk over one file that builds the switch's edits.
struct Builder<'a> {
    workspace: &'a Workspace,
    id: FileId,
    file: &'a DicomFile,
    /// The value edits, in file order.
    values: Vec<Edit>,
    /// The nested (0008,0005) to set, in file order.
    charsets: Vec<Edit>,
}

impl Builder<'_> {
    fn label(&self, path: &ElementPath) -> String {
        element_label(self.file, path, self.workspace.private_dictionaries())
    }

    /// The character set `data_set` declares, strictly parsed, or `outer`
    /// when it declares none.
    fn governing(
        &self,
        data_set: &DataSet,
        steps: &[PathStep],
        outer: &SpecificCharacterSet,
    ) -> Result<SpecificCharacterSet, SwitchError> {
        let Some(value) = declared(data_set) else {
            return Ok(outer.clone());
        };
        SpecificCharacterSet::parse(&value).map_err(|error| {
            let path = ElementPath::nested(steps.to_vec(), SPECIFIC_CHARACTER_SET);
            SwitchError::UnknownCharacterSet {
                label: self.label(&path),
                path,
                error,
            }
        })
    }

    /// Walks `data_set`, at `steps`, whose text `outer` governs unless it
    /// declares its own. `addressable` is false inside an element an edit
    /// cannot reach.
    fn data_set(
        &mut self,
        data_set: &DataSet,
        steps: &[PathStep],
        outer: &SpecificCharacterSet,
        addressable: bool,
    ) -> Result<(), SwitchError> {
        let charset = self.governing(data_set, steps, outer)?;
        let target = utf8();
        for (index, element) in data_set.elements.iter().enumerate() {
            let first = data_set.elements[..index]
                .iter()
                .all(|e| e.tag != element.tag);
            let reachable = addressable && first;
            let path = ElementPath::nested(steps.to_vec(), element.tag);
            match &element.value {
                Value::Sequence(sequence) => {
                    for (item, contents) in sequence.items.iter().enumerate() {
                        let mut inner = steps.to_vec();
                        inner.push(PathStep {
                            sequence: element.tag,
                            item,
                        });
                        self.data_set(&contents.data_set, &inner, &charset, reachable)?;
                    }
                }
                Value::Bytes(bytes) => {
                    if steps.is_empty() && element.tag == SPECIFIC_CHARACTER_SET {
                        continue;
                    }
                    if element.tag == SPECIFIC_CHARACTER_SET {
                        if declared(data_set).as_deref() != Some(ISO_IR_192) && reachable {
                            self.charsets
                                .push(Edit::set_value(self.id, path, ISO_IR_192));
                        }
                        continue;
                    }
                    let Some(vr) = element.vr.as_str().filter(|vr| CHARSET_VRS.contains(vr)) else {
                        continue;
                    };
                    let text =
                        charset
                            .decode(vr, bytes)
                            .map_err(|error| SwitchError::Unreadable {
                                label: self.label(&path),
                                path: path.clone(),
                                charset: charset_label(&charset),
                                error,
                            })?;
                    let same = target.encode(vr, &text).expect("UTF-8 can write any text");
                    if same == *bytes {
                        continue;
                    }
                    // Without its padding, which the file pads again.
                    let encoded = target
                        .encode(vr, text.trim_end_matches(' '))
                        .expect("UTF-8 can write any text");
                    if !reachable {
                        return Err(SwitchError::NotAddressable {
                            label: self.label(&path),
                        });
                    }
                    self.values.push(Edit::set_value(self.id, path, encoded));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

impl Workspace {
    /// Whether *Switch file to UTF-8 (ISO_IR 192)* can be offered for
    /// `file`: it is open, its body is not deflated, and its (0008,0005) is
    /// not already `ISO_IR 192`.
    pub fn can_switch_to_utf8(&self, file: FileId) -> bool {
        self.get(file).is_some_and(|open| {
            !open.file.transfer_syntax.deflated
                && declared(&open.file.body).as_deref() != Some(ISO_IR_192)
        })
    }

    /// The edits that switch `file` to UTF-8 (ISO_IR 192), changing nothing
    /// (see the module's documentation): each text value that changes, then
    /// each nested (0008,0005), then the top-level one, set or added.
    pub fn switch_to_utf8_edits(&self, file: FileId) -> Result<Vec<Edit>, SwitchError> {
        let open = self.get(file).ok_or(SwitchError::FileNotOpen(file))?;
        let dicom = &open.file;
        if dicom.transfer_syntax.deflated {
            return Err(SwitchError::Deflated);
        }
        if declared(&dicom.body).as_deref() == Some(ISO_IR_192) {
            return Err(SwitchError::AlreadyUtf8);
        }
        if not_all_loaded(dicom) {
            return Err(SwitchError::NotAllLoaded);
        }
        let mut builder = Builder {
            workspace: self,
            id: file,
            file: dicom,
            values: Vec::new(),
            charsets: Vec::new(),
        };
        builder.data_set(&dicom.body, &[], &SpecificCharacterSet::default(), true)?;
        let mut edits = builder.values;
        edits.append(&mut builder.charsets);
        let top = ElementPath::top(SPECIFIC_CHARACTER_SET);
        edits.push(match dicom.body.get(SPECIFIC_CHARACTER_SET) {
            Some(_) => Edit::set_value(file, top, ISO_IR_192),
            None => Edit::InsertElement {
                file,
                path: top,
                element: Element {
                    tag: SPECIFIC_CHARACTER_SET,
                    vr: Vr(*b"CS"),
                    form: if dicom.transfer_syntax.explicit_vr {
                        HeaderForm::Explicit16
                    } else {
                        HeaderForm::Implicit
                    },
                    length: Length::Defined(ISO_IR_192.len() as u32),
                    value: Value::Bytes(ISO_IR_192.as_bytes().to_vec()),
                    private_creator: None,
                    offset: 0,
                },
            },
        });
        Ok(edits)
    }

    /// Switches `file` to UTF-8 (ISO_IR 192), as one
    /// [`CommandKind::SwitchToUtf8`] command asked for by `source`, and
    /// returns it. Refused, changing nothing, for the reasons of
    /// [`Workspace::switch_to_utf8_edits`] and when the command is.
    pub fn switch_to_utf8(
        &mut self,
        file: FileId,
        source: Source,
    ) -> Result<&Command, SwitchError> {
        let edits = self.switch_to_utf8_edits(file)?;
        self.apply(CommandKind::SwitchToUtf8, edits, source)
            .map_err(SwitchError::Apply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Change;
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::element_at;
    use crate::tags::path::tests::{file as tree_file, sq, text};
    use crate::workspace::Location;
    use sigiledit_dicom::{PixelDataInfo, TransferSyntax};

    const ID: FileId = FileId(0);
    const INSTITUTION: u32 = 0x0008_0080;
    const BEAMS: u32 = 0x300A_00B0;
    const BEAM_NAME: u32 = 0x300A_00C2;
    const CONTROL_POINTS: u32 = 0x300A_0111;
    /// (0008,1040) Institutional Department Name, LO, two levels down.
    const DEPARTMENT: u32 = 0x0008_1040;

    fn workspace(file: DicomFile) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: vec![Loaded {
                location: Location::Disk("/p/a.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/p".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    fn beam(item: usize) -> PathStep {
        PathStep {
            sequence: BEAMS,
            item,
        }
    }

    fn control_point() -> PathStep {
        PathStep {
            sequence: CONTROL_POINTS,
            item: 0,
        }
    }

    /// The tree file with Latin-1 text at the top level and two levels
    /// down, beside ASCII text and values of other VRs.
    fn latin1_file() -> DicomFile {
        let mut file = tree_file();
        file.body
            .elements
            .insert(1, text(INSTITUTION, b"LO", b"Klinik Z\xfcrich "));
        let Value::Sequence(beams) = &mut file.body.elements[4].value else {
            panic!("the beam sequence");
        };
        beams.items[0]
            .data_set
            .elements
            .insert(1, text(BEAM_NAME, b"LO", b"B\xf6gen 1 "));
        let Value::Sequence(points) = &mut beams.items[0].data_set.elements[2].value else {
            panic!("the control point sequence");
        };
        points.items[0]
            .data_set
            .elements
            .push(text(DEPARTMENT, b"LO", b"\xc9tape"));
        file
    }

    fn text_at(workspace: &Workspace, path: &ElementPath) -> String {
        let file = &workspace.get(ID).unwrap().file;
        let charset = crate::text::charset_of(file);
        let element = element_at(file, path).unwrap();
        let Value::Bytes(bytes) = &element.value else {
            panic!("a value");
        };
        charset
            .decode(element.vr.as_str().unwrap(), bytes)
            .unwrap()
            .trim_end()
            .to_owned()
    }

    // @req-8.5 @unit: text reads the same after the switch, at every depth.
    #[test]
    fn text_at_every_depth_reads_the_same_in_utf8() {
        let mut workspace = workspace(latin1_file());
        let institution = ElementPath::top(INSTITUTION);
        let beam_name = ElementPath::nested(vec![beam(0)], BEAM_NAME);
        let deep = ElementPath::nested(vec![beam(0), control_point()], DEPARTMENT);
        let before: Vec<String> = [&institution, &beam_name, &deep]
            .iter()
            .map(|path| text_at(&workspace, path))
            .collect();
        assert_eq!(before, ["Klinik Zürich", "Bögen 1", "Étape"]);

        let command = workspace.switch_to_utf8(ID, Source::User).unwrap().clone();
        assert_eq!(command.kind, CommandKind::SwitchToUtf8);
        assert_eq!(command.description.title, "Switch to UTF-8 (ISO_IR 192)");
        let file = &workspace.get(ID).unwrap().file;
        assert_eq!(crate::text::charset_of(file).name(), ISO_IR_192);
        let after: Vec<String> = [&institution, &beam_name, &deep]
            .iter()
            .map(|path| text_at(&workspace, path))
            .collect();
        assert_eq!(after, before);
        assert_eq!(
            element_at(file, &institution).unwrap().value,
            Value::Bytes("Klinik Zürich".as_bytes().to_vec())
        );
        // One line per changed element, the character set's last.
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "Institution Name: Klinik Zürich → Klinik Zürich",
                "Beam Name [beam 1]: Bögen 1 → Bögen 1",
                "Institutional Department Name [beam 1, cp 1]: Étape → Étape",
                "Specific Character Set: ISO_IR 100 → ISO_IR 192",
            ]
        );
    }

    // @req-8.5 @unit: other elements are untouched, and ASCII text adds no
    // change.
    #[test]
    fn only_text_that_changes_and_the_character_set_are_edited() {
        let mut file = latin1_file();
        file.body
            .elements
            .push(text(0x0008_0020, b"DA", b"20261206"));
        file.body
            .elements
            .push(text(0x0008_0018, b"UI", b"1.2.3\0"));
        // A value stored as UN is bytes, not text.
        file.body
            .elements
            .push(text(0x0009_1001, b"UN", b"M\xfcller"));
        let workspace = workspace(file);
        let edits = workspace.switch_to_utf8_edits(ID).unwrap();
        let paths: Vec<&ElementPath> = edits.iter().map(Edit::path).collect();
        assert_eq!(
            paths,
            [
                &ElementPath::top(INSTITUTION),
                &ElementPath::nested(vec![beam(0)], BEAM_NAME),
                &ElementPath::nested(vec![beam(0), control_point()], DEPARTMENT),
                &ElementPath::top(SPECIFIC_CHARACTER_SET),
            ]
        );
        // An ASCII file changes only its character set.
        let ascii = workspace_for(tree_file());
        assert_eq!(
            ascii.switch_to_utf8_edits(ID).unwrap(),
            [Edit::set_value(
                ID,
                ElementPath::top(SPECIFIC_CHARACTER_SET),
                ISO_IR_192
            )]
        );
    }

    fn workspace_for(file: DicomFile) -> Workspace {
        workspace(file)
    }

    // @req-8.5 @unit: one entry in pending changes, one undo.
    #[test]
    fn the_switch_is_one_pending_command_that_one_undo_reverts() {
        let file = latin1_file();
        let mut workspace = workspace(file.clone());
        workspace.switch_to_utf8(ID, Source::User).unwrap();
        assert_eq!(workspace.pending().len(), 1);
        assert_ne!(workspace.get(ID).unwrap().file, file);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);
        assert!(workspace.pending().is_empty());
    }

    #[test]
    fn an_absent_character_set_is_added_in_tag_order() {
        let mut file = latin1_file();
        file.body.elements.remove(0);
        // Without (0008,0005), the default repertoire: ASCII reads the same.
        for element in &mut file.body.elements {
            if element.tag == INSTITUTION {
                *element = text(INSTITUTION, b"LO", b"Clinic");
            }
        }
        let Value::Sequence(beams) = &mut file.body.elements[3].value else {
            panic!("the beam sequence");
        };
        beams.items[0].data_set.elements.remove(1);
        beams.items[0].data_set.elements[1] = sq(
            CONTROL_POINTS,
            vec![vec![text(0x300A_011E, b"DS", b"181.0 ")]],
        );
        let mut workspace = workspace(file.clone());
        let command = workspace.switch_to_utf8(ID, Source::User).unwrap().clone();
        let [Change::InsertElement { index, element, .. }] = command.changes.as_slice() else {
            panic!("one insertion: {:?}", command.changes);
        };
        // First, before Institution Name.
        assert_eq!(*index, 0);
        assert_eq!(element.form, HeaderForm::Explicit16);
        assert_eq!(
            command.description.lines[0].text,
            "Specific Character Set: (absent) → ISO_IR 192"
        );
        let edited = &workspace.get(ID).unwrap().file;
        assert_eq!(edited.body.elements[0].tag, SPECIFIC_CHARACTER_SET);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);

        // In an implicit VR file, the header has no VR.
        let mut implicit = file;
        implicit.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2");
        let edits = workspace_for(implicit).switch_to_utf8_edits(ID).unwrap();
        let [Edit::InsertElement { element, .. }] = edits.as_slice() else {
            panic!("one insertion: {edits:?}");
        };
        assert_eq!(element.form, HeaderForm::Implicit);
    }

    #[test]
    fn a_nested_character_set_governs_its_item_and_is_set_too() {
        let mut file = latin1_file();
        let Value::Sequence(beams) = &mut file.body.elements[4].value else {
            panic!("the beam sequence");
        };
        // The second beam is in Cyrillic: 0xB1 is Б there, ± in Latin-1.
        let second = &mut beams.items[1].data_set.elements;
        second.insert(0, text(SPECIFIC_CHARACTER_SET, b"CS", b"ISO_IR 144"));
        second.push(text(BEAM_NAME, b"LO", b"\xb1"));
        let mut workspace = workspace(file);
        workspace.switch_to_utf8(ID, Source::User).unwrap();
        let file = &workspace.get(ID).unwrap().file;
        let nested = ElementPath::nested(vec![beam(1)], BEAM_NAME);
        assert_eq!(
            element_at(file, &nested).unwrap().value,
            Value::Bytes("Б".as_bytes().to_vec())
        );
        let nested_charset = ElementPath::nested(vec![beam(1)], SPECIFIC_CHARACTER_SET);
        assert_eq!(
            element_at(file, &nested_charset).unwrap().value,
            Value::Bytes(ISO_IR_192.as_bytes().to_vec())
        );
    }

    // @req-8.5 @unit: text that does not read stops the switch, naming the
    // element, and nothing changes.
    #[test]
    fn a_value_that_does_not_read_stops_the_switch_and_names_it() {
        let mut latin1 = latin1_file();
        let Value::Sequence(beams) = &mut latin1.body.elements[4].value else {
            panic!("the beam sequence");
        };
        // 0x81 is a C1 control, not a character of Latin-1.
        beams.items[0].data_set.elements[1] = text(BEAM_NAME, b"LO", b"A\x81B ");
        let mut workspace = workspace(latin1.clone());
        let refused = workspace.switch_to_utf8(ID, Source::User).unwrap_err();
        let SwitchError::Unreadable { path, label, .. } = &refused else {
            panic!("unreadable: {refused:?}");
        };
        assert_eq!(*path, ElementPath::nested(vec![beam(0)], BEAM_NAME));
        assert_eq!(label, "Beam Name [beam 1]");
        assert_eq!(
            refused.to_string(),
            "Beam Name [beam 1] can't be read in ISO_IR 100 (Latin-1): byte 81H at offset 1 is \
             not a character of the declared character sets"
        );
        assert_eq!(workspace.get(ID).unwrap().file, latin1);
        assert!(workspace.pending().is_empty());
    }

    #[test]
    fn an_unknown_character_set_is_not_guessed() {
        let mut file = latin1_file();
        file.body.elements[0] = text(SPECIFIC_CHARACTER_SET, b"CS", b"ISO_IR 999");
        let refused = workspace(file).switch_to_utf8_edits(ID).unwrap_err();
        assert!(matches!(
            refused,
            SwitchError::UnknownCharacterSet {
                error: CharsetError::UnknownTerm(_),
                ..
            }
        ));
        assert_eq!(
            refused.to_string(),
            "Specific Character Set can't be used: \"ISO_IR 999\" is not a Defined Term of \
             Specific Character Set"
        );
    }

    #[test]
    fn a_utf8_deflated_or_partly_loaded_file_is_not_switched() {
        let mut utf8 = tree_file();
        utf8.body.elements[0] = text(SPECIFIC_CHARACTER_SET, b"CS", b"ISO_IR 192");
        let workspace = workspace(utf8);
        assert!(!workspace.can_switch_to_utf8(ID));
        assert_eq!(
            workspace.switch_to_utf8_edits(ID),
            Err(SwitchError::AlreadyUtf8)
        );
        assert!(!workspace.can_switch_to_utf8(FileId(9)));
        assert_eq!(
            workspace.switch_to_utf8_edits(FileId(9)),
            Err(SwitchError::FileNotOpen(FileId(9)))
        );

        let mut deflated = tree_file();
        deflated.transfer_syntax = TransferSyntax::from_uid("1.2.840.10008.1.2.1.99");
        let workspace = workspace_for(deflated);
        assert!(!workspace.can_switch_to_utf8(ID));
        assert_eq!(
            workspace.switch_to_utf8_edits(ID),
            Err(SwitchError::Deflated)
        );

        // Pixel Data ends at byte 1,000, but the file goes on.
        let mut partial = tree_file();
        partial.pixel_data = Some(PixelDataInfo {
            tag: 0x7FE0_0010,
            offset: Some(900),
            length: Length::Defined(100),
            encapsulated: false,
            scanned_length: None,
        });
        partial.source_len = 1_010;
        let mut whole = partial.clone();
        whole.source_len = 1_000;
        let workspace = workspace_for(partial);
        assert!(workspace.can_switch_to_utf8(ID));
        assert_eq!(
            workspace.switch_to_utf8_edits(ID),
            Err(SwitchError::NotAllLoaded)
        );
        assert!(workspace_for(whole).switch_to_utf8_edits(ID).is_ok());
    }

    #[test]
    fn text_to_switch_that_no_edit_can_address_stops_the_switch() {
        let mut file = tree_file();
        // The second Patient's Name repeats the tag.
        file.body.elements[2] = text(0x0010_0010, b"PN", b"M\xfcller^A ");
        let refused = workspace(file).switch_to_utf8_edits(ID).unwrap_err();
        assert_eq!(
            refused,
            SwitchError::NotAddressable {
                label: "Patient's Name".to_owned()
            }
        );
    }
}
