// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! *Add missing attributes* (requirement 4.7): the Type 1 and Type 2
//! attributes the modules require at one place of a file and the file lacks
//! there, and the ones the user picks added, empty or with a value, as one
//! command.
//!
//! - [`Workspace::missing_attributes`] lists them at an [`AddTarget`], the
//!   place [`Workspace::add_target`] gives for the selected row: the body's
//!   top level or one sequence item, at any depth. The IOD comes from the
//!   file's SOP Class UID, found as the tag info card finds it.
//! - [`Workspace::add_missing`] adds the chosen ones in tag order as one
//!   [`CommandKind::AddMissing`] command, one line each in pending changes
//!   and one undo. A typed value is checked as an in-place edit checks it;
//!   one that cannot be stored refuses the whole add.
//!   [`Workspace::add_missing_many`] does the same at several places, in one
//!   file or several, as one command, as "Fix all of this kind" (13.2) adds.
//!
//! The modules that count are the IOD's M modules, and any C or U module
//! that already has an attribute in the file: one of its top-level
//! attributes in the body's top level, or for a functional group macro in
//! the functional group item on the way. Module conditions and the
//! conditions of Type 1C and 2C attributes are not evaluated: those
//! attributes are never listed, nor Type 3 ones, private elements, the File
//! Meta Information or any attribute already present, even empty. Nothing is
//! written to disk.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use sigiledit_dicom::{DicomFile, ElementPath, Length, PathStep, Value, pad_value};
use sigiledit_standard::{self as standard, Iod, IodRowKind, TagPattern};

use crate::adding::{AddTarget, NotAddable, offered_tag};
use crate::commands::{ApplyError, Command, CommandKind, Edit, Source};
use crate::editing::has_text_form;
use crate::tags::card::iod_of;
use crate::tags::path::data_set_at;
use crate::tags::rows::tag_text;
use crate::validate::{self, Validity};
use crate::workspace::{FileId, Workspace};

/// The Type that makes an attribute required at its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RequiredType {
    /// Type 1: present, with a value.
    One,
    /// Type 2: present, may be empty.
    Two,
}

impl RequiredType {
    /// The reason the panel gives: *DICOM Type 1* or *DICOM Type 2*.
    pub fn reason(self) -> &'static str {
        match self {
            RequiredType::One => "DICOM Type 1",
            RequiredType::Two => "DICOM Type 2",
        }
    }

    fn of(attribute_type: &str) -> Option<RequiredType> {
        match attribute_type {
            "1" => Some(RequiredType::One),
            "2" => Some(RequiredType::Two),
            _ => None,
        }
    }
}

/// One attribute required at a place and not in the file there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingAttribute {
    /// The tag.
    pub tag: u32,
    /// The tag as the tag tree writes it: `(300A,0007)`.
    pub tag_text: String,
    /// The name, from the bundled dictionary.
    pub name: String,
    /// The VR it is added with: the first the dictionary gives.
    pub vr: String,
    /// The dictionary's VM, which a typed value is checked against.
    pub vm: String,
    /// The Type that requires it; Type 1 when two modules disagree.
    pub required: RequiredType,
    /// Whether a value can be typed for it: false for a sequence, added
    /// with no items, and for a VR with no text form, added empty.
    pub takes_value: bool,
}

/// What [`Workspace::missing_attributes`] finds at a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingList {
    /// The place.
    pub target: AddTarget,
    /// The modules that require at least one of the attributes, in the
    /// IOD's order, each as `RT General Plan Module`.
    pub modules: Vec<String>,
    /// The attributes, in tag order. Empty when nothing is missing.
    pub attributes: Vec<MissingAttribute>,
}

impl MissingList {
    /// The line under the panel's title: *Required at this location and not
    /// in the file · Patient Module, RT General Plan Module*. Empty when
    /// nothing is missing.
    pub fn modules_text(&self) -> String {
        if self.modules.is_empty() {
            return String::new();
        }
        format!(
            "Required at this location and not in the file · {}",
            self.modules.join(", ")
        )
    }

    /// The attribute with `tag`, when it is listed.
    pub fn get(&self, tag: u32) -> Option<&MissingAttribute> {
        self.attributes.iter().find(|a| a.tag == tag)
    }
}

/// One attribute the user picked, with the value typed for it; empty adds
/// it with zero length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissingChoice {
    /// The tag.
    pub tag: u32,
    /// The value as typed.
    pub value: String,
}

impl MissingChoice {
    /// `tag`, to be added empty.
    pub fn empty(tag: u32) -> Self {
        MissingChoice {
            tag,
            value: String::new(),
        }
    }
}

/// Why nothing was listed or added. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddMissingError {
    /// The file's SOP class has no IOD in the bundled standard.
    NoIod,
    /// The place is not in the file.
    NotAddable(NotAddable),
    /// No attribute was chosen.
    NothingChosen,
    /// A chosen tag is not among the missing attributes at the place.
    NotListed(u32),
    /// A typed value cannot be stored.
    Blocked {
        /// The attribute.
        tag: u32,
        /// Why, as the in-place edit says it.
        reason: String,
    },
    /// The command was refused.
    Apply(ApplyError),
}

impl fmt::Display for AddMissingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddMissingError::NoIod => f.write_str(
                "The file's SOP class has no IOD in the bundled standard. Nothing was added.",
            ),
            AddMissingError::NotAddable(why) => write!(f, "{why}. Nothing was added."),
            AddMissingError::NothingChosen => {
                f.write_str("No attribute is ticked. Nothing was added.")
            }
            AddMissingError::NotListed(tag) => write!(
                f,
                "{} is not missing here. Nothing was added.",
                tag_text(*tag)
            ),
            AddMissingError::Blocked { tag, reason } => {
                write!(f, "{}: {reason} Nothing was added.", tag_text(*tag))
            }
            AddMissingError::Apply(error) => {
                write!(f, "Can't be added: {error}. Nothing was added.")
            }
        }
    }
}

impl std::error::Error for AddMissingError {}

impl From<NotAddable> for AddMissingError {
    fn from(why: NotAddable) -> Self {
        AddMissingError::NotAddable(why)
    }
}

/// The exact tag `text` writes, such as `(300A,0007)`; `None` for a
/// repeating one such as `(60xx,3000)`.
pub(crate) fn exact_tag(text: &str) -> Option<u32> {
    TagPattern::parse(text)
        .filter(TagPattern::is_exact)
        .map(|pattern| pattern.value)
}

/// Whether `iod`'s module counts at `steps` of `file`: an M module always;
/// a C or U module when one of its top-level attributes is in the body's
/// top level, or for a functional group macro, in the functional group item
/// at the start of `steps`.
pub(crate) fn counts(iod: &Iod, file: &DicomFile, steps: &[PathStep]) -> bool {
    if iod.usage == "M" {
        return true;
    }
    let set = match iod.kind {
        IodRowKind::Module => Some(&file.body),
        IodRowKind::FunctionalGroup => steps
            .first()
            .and_then(|&step| data_set_at(file, &ElementPath::nested(vec![step], 0xFFFF_FFFF))),
    };
    let Some(set) = set else {
        return false;
    };
    let Some(top) = standard::module_index().expand_to_depth(&iod.module_table, 1) else {
        return false;
    };
    top.iter()
        .filter_map(|location| exact_tag(&location.row.tag))
        .any(|tag| set.get(tag).is_some())
}

impl Workspace {
    /// Whether the SOP Class UID of `file` names an IOD in the bundled
    /// standard, found as the tag info card finds it. False when the file is
    /// not open.
    pub fn has_iod(&self, file: FileId) -> bool {
        self.get(file)
            .is_some_and(|open| iod_of(&open.file).is_some())
    }

    /// The Type 1 and Type 2 attributes the modules require at `target` and
    /// the file lacks there, in tag order, with the modules that require
    /// them. Refused when the file's SOP class has no IOD in the bundled
    /// standard, and when the place is not in the file. See the module
    /// documentation for which modules count and what is never listed.
    pub fn missing_attributes(&self, target: &AddTarget) -> Result<MissingList, AddMissingError> {
        let open = self.get(target.file).ok_or(NotAddable::NotFound)?;
        let (table, _) = iod_of(&open.file).ok_or(AddMissingError::NoIod)?;
        if target.data_set(self).is_none() {
            return Err(NotAddable::NotFound.into());
        }
        let sequences: Vec<u32> = target.steps.iter().map(|step| step.sequence).collect();

        let mut counted: HashMap<*const Iod, bool> = HashMap::new();
        // Each tag with its attribute and the modules requiring it.
        let mut found: BTreeMap<u32, (MissingAttribute, Vec<*const Iod>)> = BTreeMap::new();
        let mut order: Vec<&Iod> = Vec::new();
        for (iod, location) in standard::attributes_at(&table, &sequences) {
            let key: *const Iod = iod;
            if !*counted
                .entry(key)
                .or_insert_with(|| counts(iod, &open.file, &target.steps))
            {
                continue;
            }
            let Some(required) = RequiredType::of(&location.row.attribute_type) else {
                continue;
            };
            let Some(tag) = exact_tag(&location.row.tag) else {
                continue;
            };
            if standard::tag::is_private(tag) {
                continue;
            }
            let Some(row) = standard::element(tag).filter(|row| offered_tag(tag, row).is_some())
            else {
                continue;
            };
            if target.holds(self, tag) {
                continue;
            }
            if !order.iter().any(|seen| std::ptr::eq(*seen, iod)) {
                order.push(iod);
            }
            let vr = row.vr[0].clone();
            let entry = found.entry(tag).or_insert_with(|| {
                (
                    MissingAttribute {
                        tag,
                        tag_text: tag_text(tag),
                        name: row.name.clone(),
                        takes_value: has_text_form(&vr),
                        vr,
                        vm: row.vm.clone(),
                        required,
                    },
                    Vec::new(),
                )
            });
            entry.0.required = entry.0.required.min(required);
            if !entry.1.contains(&key) {
                entry.1.push(key);
            }
        }
        let modules = order
            .iter()
            .map(|iod| format!("{} Module", iod.module))
            .collect();
        Ok(MissingList {
            target: target.clone(),
            modules,
            attributes: found
                .into_values()
                .map(|(attribute, _)| attribute)
                .collect(),
        })
    }

    /// Adds the attributes of `choices` at `target`, each empty (zero
    /// length) or with its typed value, a sequence with no items, in tag
    /// order, as one [`CommandKind::AddMissing`] command asked for by
    /// `source`, and returns it: one line each in pending changes, and one
    /// undo. Refused, changing nothing, when nothing is chosen, a chosen tag
    /// is not missing there, a value cannot be stored (checked as an
    /// in-place edit checks it, with no override), or the file refuses an
    /// element. Nothing is written to disk.
    pub fn add_missing(
        &mut self,
        target: &AddTarget,
        choices: &[MissingChoice],
        source: Source,
    ) -> Result<&Command, AddMissingError> {
        self.add_missing_many(&[(target.clone(), choices.to_vec())], source)
    }

    /// [`Workspace::add_missing`] at several places, in one file or in
    /// several: the attributes of each place's choices added there, as one
    /// [`CommandKind::AddMissing`] command, one line each and one undo, as
    /// "Fix all of this kind" (13.2) adds them. Refused, changing nothing,
    /// when no place is given, or for any place as `add_missing` refuses it.
    pub fn add_missing_many(
        &mut self,
        places: &[(AddTarget, Vec<MissingChoice>)],
        source: Source,
    ) -> Result<&Command, AddMissingError> {
        if places.is_empty() {
            return Err(AddMissingError::NothingChosen);
        }
        let mut edits = Vec::new();
        for (target, choices) in places {
            edits.extend(self.missing_edits(target, choices)?);
        }
        self.apply(CommandKind::AddMissing, edits, source)
            .map_err(AddMissingError::Apply)
    }

    /// The edits that add the attributes of `choices` at `target`, in tag
    /// order, as [`Workspace::add_missing`] describes. Changes nothing.
    fn missing_edits(
        &self,
        target: &AddTarget,
        choices: &[MissingChoice],
    ) -> Result<Vec<Edit>, AddMissingError> {
        let list = self.missing_attributes(target)?;
        if choices.is_empty() {
            return Err(AddMissingError::NothingChosen);
        }
        let mut chosen: BTreeMap<u32, (&MissingAttribute, &str)> = BTreeMap::new();
        for choice in choices {
            let attribute = list
                .get(choice.tag)
                .ok_or(AddMissingError::NotListed(choice.tag))?;
            chosen
                .entry(choice.tag)
                .or_insert((attribute, choice.value.as_str()));
        }
        let mut edits = Vec::with_capacity(chosen.len());
        for (tag, (attribute, value)) in chosen {
            let mut element = target.new_element(tag, &attribute.vr);
            if !value.is_empty() {
                let blocked = |reason: String| AddMissingError::Blocked { tag, reason };
                if let Validity::Blocked(why) =
                    validate::check(&attribute.vr, &attribute.vm, &target.charset, value)
                {
                    return Err(blocked(why.reason));
                }
                let bytes = validate::encode(&attribute.vr, value, &target.charset, target.order)
                    .map_err(|failure| blocked(failure.to_string()))?;
                let bytes = pad_value(element.vr, bytes);
                element.length = Length::Defined(bytes.len() as u32);
                element.value = Value::Bytes(bytes);
            }
            edits.push(Edit::InsertElement {
                file: target.file,
                path: target.path(tag),
                element,
            });
        }
        Ok(edits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Change;
    use crate::open::{LoadBatch, Loaded};
    use crate::tags::path::{NodePath, Part, element_at};
    use crate::workspace::Location;
    use sigiledit_dicom::{LoadMode, Vr, parse_bytes};

    const ID: FileId = FileId(0);
    const SOP_CLASS_UID: u32 = 0x0008_0016;
    const RT_PLAN_DATE: u32 = 0x300A_0006;
    const RT_PLAN_TIME: u32 = 0x300A_0007;
    const BEAMS: u32 = 0x300A_00B0;
    const CONTROL_POINTS: u32 = 0x300A_0111;
    const TREATMENT_MACHINE_NAME: u32 = 0x300A_00B2;

    /// A corpus file, parsed header-first as the app opens it.
    fn corpus_file(name: &str) -> DicomFile {
        let corpus = test_corpus::generate(test_corpus::DEFAULT_SEED);
        let file = corpus
            .files
            .iter()
            .find(|f| f.name == name)
            .expect("a corpus file");
        parse_bytes(&file.bytes, LoadMode::HeaderFirst).expect("a good file")
    }

    fn workspace(file: DicomFile) -> Workspace {
        let mut workspace = Workspace::new();
        workspace.add(LoadBatch {
            loaded: vec![Loaded {
                location: Location::Disk("/data/rtplan.dcm".into()),
                file,
                bytes: None,
                stamp: None,
            }],
            skipped: Vec::new(),
            root: "/data".into(),
            dicomdirs: Vec::new(),
        });
        workspace
    }

    /// The corpus plan without `removed` at its top level.
    fn plan_without(removed: &[u32]) -> DicomFile {
        let mut file = corpus_file("good/rtplan.dcm");
        file.body.elements.retain(|e| !removed.contains(&e.tag));
        file
    }

    fn top(workspace: &Workspace) -> AddTarget {
        workspace.add_target(ID, None).unwrap()
    }

    fn tags(list: &MissingList) -> Vec<u32> {
        list.attributes.iter().map(|a| a.tag).collect()
    }

    /// The index of `tag` in the body's top level.
    fn index_of(file: &DicomFile, tag: u32) -> usize {
        file.body
            .elements
            .iter()
            .position(|e| e.tag == tag)
            .unwrap()
    }

    fn beam(file: &DicomFile, beam: usize) -> NodePath {
        NodePath::top(Part::Body, index_of(file, BEAMS), BEAMS)
            .item_at(beam)
            .unwrap()
    }

    /// The corpus plan without `removed` in its first beam.
    fn plan_without_in_first_beam(removed: &[u32]) -> DicomFile {
        let mut file = corpus_file("good/rtplan.dcm");
        let index = index_of(&file, BEAMS);
        let Value::Sequence(beams) = &mut file.body.elements[index].value else {
            panic!("the beams");
        };
        beams.items[0]
            .data_set
            .elements
            .retain(|e| !removed.contains(&e.tag));
        file
    }

    /// The corpus plan with no Control Point Sequence (Type 1) and no
    /// Treatment Machine Name (Type 2) in its first beam.
    fn plan_without_control_points() -> DicomFile {
        plan_without_in_first_beam(&[CONTROL_POINTS, TREATMENT_MACHINE_NAME])
    }

    /// The type of `tag` at the top level of the RT Plan IOD, in any of its
    /// modules.
    fn types_at_top(tag: u32) -> Vec<String> {
        standard::attributes_at("A.20.3-1", &[])
            .into_iter()
            .filter(|(_, l)| exact_tag(&l.row.tag) == Some(tag))
            .map(|(_, l)| l.row.attribute_type.clone())
            .collect()
    }

    // @req-4.7 @unit: a missing Type 2 is listed with its module; 1C, 2C, 3
    // and present tags, even empty, are not.
    #[test]
    fn a_missing_type_2_attribute_is_listed_and_present_ones_are_not() {
        let mut file = plan_without(&[RT_PLAN_DATE]);
        // RT Plan Time present but empty.
        let time = index_of(&file, RT_PLAN_TIME);
        file.body.elements[time].value = Value::Bytes(Vec::new());
        file.body.elements[time].length = Length::Defined(0);
        let workspace = workspace(file.clone());
        let list = workspace.missing_attributes(&top(&workspace)).unwrap();
        let date = list.get(RT_PLAN_DATE).expect("RT Plan Date is listed");
        assert_eq!(date.required, RequiredType::Two);
        assert_eq!(date.required.reason(), "DICOM Type 2");
        assert_eq!(date.name, "RT Plan Date");
        assert_eq!(date.tag_text, "(300A,0006)");
        assert_eq!(date.vr, "DA");
        assert!(date.takes_value);
        assert!(
            list.modules.iter().any(|m| m == "RT General Plan Module"),
            "{:?}",
            list.modules
        );
        assert!(
            list.modules_text()
                .starts_with("Required at this location and not in the file · ")
        );
        // Present, even empty, is not listed.
        assert!(list.get(RT_PLAN_TIME).is_none());
        for attribute in &list.attributes {
            assert!(
                file.body.get(attribute.tag).is_none(),
                "{} is present",
                attribute.tag_text
            );
            let types = types_at_top(attribute.tag);
            assert!(
                types.iter().any(|t| t == "1" || t == "2"),
                "{}: {types:?}",
                attribute.tag_text
            );
            assert!(attribute.tag >> 16 != 0x0002 && attribute.tag >> 16 & 1 == 0);
        }
        // In tag order, no tag twice.
        let listed = tags(&list);
        let mut sorted = listed.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(listed, sorted);
        // RT Plan Description (300A,0004) is Type 3: never listed.
        assert_eq!(types_at_top(0x300A_0004), ["3"]);
        assert!(list.get(0x300A_0004).is_none());
    }

    // @req-4.7 @unit: inside a beam item, the item's own required
    // attributes; inside a control point, no 1C.
    #[test]
    fn inside_an_item_the_item_s_required_attributes_are_listed() {
        let file = plan_without_in_first_beam(&[TREATMENT_MACHINE_NAME]);
        let workspace = workspace(file.clone());
        let target = workspace.add_target(ID, Some(&beam(&file, 0))).unwrap();
        let list = workspace.missing_attributes(&target).unwrap();
        let machine = list.get(0x300A_00B2).expect("Treatment Machine Name");
        assert_eq!(machine.required, RequiredType::Two);
        assert_eq!(list.modules, ["RT Beams Module"]);
        // Present ones are not listed.
        for present in [0x300A_00C0, CONTROL_POINTS, 0x300A_00C4] {
            assert!(list.get(present).is_none());
        }
        // Nothing of the top level.
        assert!(list.get(RT_PLAN_DATE).is_none());
        assert!(list.attributes.iter().all(|a| a.vr != "SQ"), "{list:?}");

        // The second control point of the first beam: Gantry Angle is 1C.
        let point = beam(&file, 0)
            .element_at(
                {
                    let Value::Sequence(beams) = &file.body.get(BEAMS).unwrap().value else {
                        panic!("beams")
                    };
                    beams.items[0]
                        .data_set
                        .elements
                        .iter()
                        .position(|e| e.tag == CONTROL_POINTS)
                        .unwrap()
                },
                CONTROL_POINTS,
            )
            .unwrap()
            .item_at(1)
            .unwrap();
        let target = workspace.add_target(ID, Some(&point)).unwrap();
        assert_eq!(target.steps.len(), 2);
        let list = workspace.missing_attributes(&target).unwrap();
        assert!(list.get(0x300A_011E).is_none(), "Gantry Angle is 1C");
        assert!(
            list.get(0x300A_0112).is_none(),
            "Control Point Index is there"
        );
    }

    // @req-4.7 @unit: a C or U module counts once it has an attribute in
    // the file.
    #[test]
    fn a_c_or_u_module_counts_only_with_an_attribute_in_the_file() {
        const FRAME_OF_REFERENCE_UID: u32 = 0x0020_0052;
        const POSITION_REFERENCE: u32 = 0x0020_1040;
        // Frame of Reference is a U module of RT Plan.
        let frame = standard::iod_modules("A.20.3-1")
            .into_iter()
            .find(|m| m.module == "Frame of Reference")
            .unwrap();
        assert_eq!(frame.usage, "U");
        let mut workspace = workspace(plan_without(&[FRAME_OF_REFERENCE_UID, POSITION_REFERENCE]));
        let target = top(&workspace);
        let list = workspace.missing_attributes(&target).unwrap();
        assert!(
            !list
                .modules
                .iter()
                .any(|m| m == "Frame of Reference Module")
        );
        assert!(list.get(FRAME_OF_REFERENCE_UID).is_none());
        assert!(!counts(frame, &workspace.get(ID).unwrap().file, &[]));

        // One of its attributes in the file: the other is listed, Type 1.
        workspace
            .add_element(&target, POSITION_REFERENCE, "LO", Source::User)
            .unwrap();
        let list = workspace.missing_attributes(&target).unwrap();
        assert_eq!(
            list.get(FRAME_OF_REFERENCE_UID).map(|a| a.required),
            Some(RequiredType::One)
        );
        assert!(
            list.modules
                .iter()
                .any(|m| m == "Frame of Reference Module")
        );
        // An M module counts with nothing of it in the file.
        let mandatory = standard::iod_modules("A.20.3-1")
            .into_iter()
            .find(|m| m.module == "RT General Plan")
            .unwrap();
        let mut empty = workspace.get(ID).unwrap().file.clone();
        empty.body = sigiledit_dicom::DataSet::default();
        assert!(counts(mandatory, &empty, &[]));
        assert!(!counts(frame, &empty, &[]));
    }

    // @req-4.7 @unit: no IOD, no list.
    #[test]
    fn a_sop_class_with_no_iod_lists_nothing() {
        let mut workspace = workspace(corpus_file("good/rtplan.dcm"));
        assert!(workspace.has_iod(ID));
        assert!(!workspace.has_iod(FileId(9)));
        workspace
            .apply(
                CommandKind::SetValue,
                vec![Edit::set_value(
                    ID,
                    ElementPath::top(SOP_CLASS_UID),
                    "1.2.3",
                )],
                Source::User,
            )
            .unwrap();
        assert!(!workspace.has_iod(ID));
        assert_eq!(
            workspace.missing_attributes(&top(&workspace)),
            Err(AddMissingError::NoIod)
        );
    }

    // @req-4.7 @unit: two rows, one empty and one with a value, as one
    // command in tag order; one undo removes them both.
    #[test]
    fn chosen_attributes_are_added_in_tag_order_as_one_command() {
        let file = plan_without(&[RT_PLAN_DATE, RT_PLAN_TIME]);
        let mut workspace = workspace(file.clone());
        let target = top(&workspace);
        let command = workspace
            .add_missing(
                &target,
                &[
                    MissingChoice::empty(RT_PLAN_TIME),
                    MissingChoice {
                        tag: RT_PLAN_DATE,
                        value: "20260102".to_owned(),
                    },
                ],
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddMissing);
        assert_eq!(command.description.title, "Add 2 missing attributes");
        let lines: Vec<&str> = command
            .description
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "RT Plan Date: (absent) → 20260102",
                "RT Plan Time: (absent) → (empty)"
            ]
        );
        let inserted: Vec<(u32, &Length)> = command
            .changes
            .iter()
            .map(|change| match change {
                Change::InsertElement { path, element, .. } => (path.tag, &element.length),
                other => panic!("not an insertion: {other:?}"),
            })
            .collect();
        assert_eq!(
            inserted,
            [
                (RT_PLAN_DATE, &Length::Defined(8)),
                (RT_PLAN_TIME, &Length::Defined(0))
            ]
        );
        let edited = workspace.get(ID).unwrap().file.clone();
        let date = edited.body.get(RT_PLAN_DATE).unwrap();
        assert_eq!(date.vr, Vr(*b"DA"));
        assert_eq!(date.value, Value::Bytes(b"20260102".to_vec()));
        // In tag order among the others.
        let all: Vec<u32> = edited.body.elements.iter().map(|e| e.tag).collect();
        let mut sorted = all.clone();
        sorted.sort();
        assert_eq!(all, sorted);
        for tag in [RT_PLAN_DATE, RT_PLAN_TIME] {
            assert!(workspace.is_pending(ID, &ElementPath::top(tag)));
        }
        assert_eq!(workspace.pending().len(), 1);
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);
        workspace.redo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, edited);
    }

    // @req-4.7 @unit: an odd value is padded; one attribute titles the
    // command by its name; a sequence is added with no items.
    #[test]
    fn a_value_is_padded_and_a_sequence_is_added_with_no_items() {
        let file = plan_without_control_points();
        let mut workspace = workspace(file.clone());
        let target = workspace.add_target(ID, Some(&beam(&file, 0))).unwrap();
        let list = workspace.missing_attributes(&target).unwrap();
        // A sequence row takes no value.
        let points = list.get(CONTROL_POINTS).expect("Control Point Sequence");
        assert_eq!(points.vr, "SQ");
        assert_eq!(points.required, RequiredType::One);
        assert!(!points.takes_value);
        let sequence = points.tag;
        let command = workspace
            .add_missing(
                &target,
                &[
                    MissingChoice {
                        tag: 0x300A_00B2,
                        value: "TB1".to_owned(),
                    },
                    MissingChoice::empty(sequence),
                ],
                Source::Agent,
            )
            .unwrap()
            .clone();
        assert_eq!(command.source, Source::Agent);
        let edited = &workspace.get(ID).unwrap().file;
        let machine = element_at(edited, &target.path(0x300A_00B2)).unwrap();
        assert_eq!(machine.value, Value::Bytes(b"TB1 ".to_vec()));
        assert_eq!(machine.length, Length::Defined(4));
        let added = element_at(edited, &target.path(sequence)).unwrap();
        assert!(matches!(&added.value, Value::Sequence(s) if s.items.is_empty()));
        workspace.undo().unwrap();

        let command = workspace
            .add_missing(&target, &[MissingChoice::empty(0x300A_00B2)], Source::User)
            .unwrap();
        assert!(
            command
                .description
                .title
                .starts_with("Add Treatment Machine Name"),
            "{}",
            command.description.title
        );
    }

    // @req-4.7 @unit: a value that cannot be stored refuses the add, and
    // nothing changes; so do no choice and a tag not listed.
    #[test]
    fn a_blocked_value_nothing_chosen_and_an_unlisted_tag_are_refused() {
        let file = plan_without(&[RT_PLAN_DATE, RT_PLAN_TIME]);
        let mut workspace = workspace(file.clone());
        let target = top(&workspace);
        let refused = workspace
            .add_missing(
                &target,
                &[
                    MissingChoice::empty(RT_PLAN_TIME),
                    MissingChoice {
                        tag: RT_PLAN_DATE,
                        value: "tomorrow".to_owned(),
                    },
                ],
                Source::User,
            )
            .unwrap_err();
        let Validity::Blocked(why) = validate::check("DA", "1", &target.charset, "tomorrow") else {
            panic!("blocked");
        };
        assert_eq!(
            refused,
            AddMissingError::Blocked {
                tag: RT_PLAN_DATE,
                reason: why.reason.clone()
            }
        );
        assert!(refused.to_string().contains(&why.reason));
        assert!(refused.to_string().ends_with("Nothing was added."));
        assert_eq!(
            workspace.add_missing(&target, &[], Source::User),
            Err(AddMissingError::NothingChosen)
        );
        // Patient's Name is present: not listed.
        assert_eq!(
            workspace.add_missing(&target, &[MissingChoice::empty(0x0010_0010)], Source::User),
            Err(AddMissingError::NotListed(0x0010_0010))
        );
        assert_eq!(workspace.get(ID).unwrap().file, file);
        assert!(workspace.pending().is_empty());
    }

    // @req-13.2 @unit: attributes added at two places, here the top level
    // and a beam, are one command, and one undo removes them all; a place
    // that refuses refuses the whole add.
    #[test]
    fn attributes_at_several_places_are_added_as_one_command() {
        let mut file = plan_without_in_first_beam(&[TREATMENT_MACHINE_NAME]);
        file.body.elements.retain(|e| e.tag != RT_PLAN_DATE);
        let mut workspace = workspace(file.clone());
        let top = top(&workspace);
        let beam = workspace.add_target(ID, Some(&beam(&file, 0))).unwrap();
        let command = workspace
            .add_missing_many(
                &[
                    (top.clone(), vec![MissingChoice::empty(RT_PLAN_DATE)]),
                    (
                        beam.clone(),
                        vec![MissingChoice::empty(TREATMENT_MACHINE_NAME)],
                    ),
                ],
                Source::User,
            )
            .unwrap()
            .clone();
        assert_eq!(command.kind, CommandKind::AddMissing);
        assert_eq!(command.changes.len(), 2);
        assert_eq!(command.description.title, "Add 2 missing attributes");
        assert_eq!(workspace.pending().len(), 1);
        let edited = &workspace.get(ID).unwrap().file;
        assert!(element_at(edited, &top.path(RT_PLAN_DATE)).is_some());
        assert!(element_at(edited, &beam.path(TREATMENT_MACHINE_NAME)).is_some());
        workspace.undo().unwrap();
        assert_eq!(workspace.get(ID).unwrap().file, file);

        // Patient's Name is present at the top level: nothing is added.
        assert_eq!(
            workspace.add_missing_many(
                &[
                    (beam, vec![MissingChoice::empty(TREATMENT_MACHINE_NAME)]),
                    (top, vec![MissingChoice::empty(0x0010_0010)]),
                ],
                Source::User,
            ),
            Err(AddMissingError::NotListed(0x0010_0010))
        );
        assert_eq!(
            workspace.add_missing_many(&[], Source::User),
            Err(AddMissingError::NothingChosen)
        );
        assert_eq!(workspace.get(ID).unwrap().file, file);
        assert!(!workspace.can_undo());
    }
}
