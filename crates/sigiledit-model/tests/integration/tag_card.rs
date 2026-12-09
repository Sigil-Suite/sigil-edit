// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration tests for requirement 3.8 (#544), on the synthetic patient's
//! RT Plan: the Type on the info card is the one for the tag's own
//! location, and the card lists an attribute's enumerated values and says
//! whether the file's value is one of them.
//!
//! The file is parsed from the tag-tree session and changed in memory only;
//! nothing is written.

use sigiledit_dicom::{
    DataSet, DicomFile, Element, ElementPath, HeaderForm, Item, Length, LoadMode, PathStep,
    Sequence, Value, Vr, parse_bytes,
};
use sigiledit_model::tags::card::{TagCard, ValueState};
use sigiledit_model::tags::{Definitions, NodePath, Part, PrivateDictionaries, card};
use sigiledit_standard::{ValueKind, locate, sop_class};
use test_corpus::{DEFAULT_SEED, tag_tree_session};

/// (0010,0022) Type of Patient ID: Type 3 at the top level of the Patient
/// Module, Type 1 in an item of its Other Patient IDs Sequence.
const TYPE_OF_PATIENT_ID: u32 = 0x0010_0022;
/// (0010,1002) Other Patient IDs Sequence.
const OTHER_PATIENT_IDS: u32 = 0x0010_1002;
/// (0010,0020) Patient ID.
const PATIENT_ID: u32 = 0x0010_0020;
/// (300A,00B0) Beam Sequence and (300A,00C4) Beam Type.
const BEAM_SEQUENCE: u32 = 0x300A_00B0;
const BEAM_TYPE: u32 = 0x300A_00C4;

/// The synthetic patient's first RT Plan, parsed whole.
fn plan() -> DicomFile {
    let file = tag_tree_session(DEFAULT_SEED)
        .into_iter()
        .find(|f| f.name.ends_with("rtplan-01.dcm"))
        .expect("the session has an RT Plan");
    parse_bytes(&file.bytes, LoadMode::Full).expect("the RT Plan parses")
}

fn text(tag: u32, vr: &[u8; 2], bytes: &[u8]) -> Element {
    Element {
        tag,
        vr: Vr(*vr),
        form: HeaderForm::Explicit16,
        length: Length::Defined(bytes.len() as u32),
        value: Value::Bytes(bytes.to_vec()),
        private_creator: None,
        offset: 0,
    }
}

/// Puts `element` into `data_set` in tag order, replacing one with its tag,
/// and returns its index.
fn put(data_set: &mut DataSet, element: Element) -> usize {
    data_set.elements.retain(|e| e.tag != element.tag);
    let index = data_set
        .elements
        .iter()
        .position(|e| e.tag > element.tag)
        .unwrap_or(data_set.elements.len());
    data_set.elements.insert(index, element);
    index
}

fn index_of(data_set: &DataSet, tag: u32) -> usize {
    data_set
        .elements
        .iter()
        .position(|e| e.tag == tag)
        .unwrap_or_else(|| panic!("({:04X},{:04X}) is in the file", tag >> 16, tag & 0xFFFF))
}

fn card_at(file: &DicomFile, path: &NodePath) -> TagCard {
    card(
        file,
        path,
        &PrivateDictionaries::new(),
        Definitions::bundled(),
    )
    .expect("a card")
}

/// The Type and module `locate` gives for `path` in `file`'s IOD.
fn located(file: &DicomFile, path: &NodePath) -> (String, String) {
    let uid = match &file.body.get(0x0008_0016).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        _ => panic!("a SOP Class UID"),
    };
    let iod = &sop_class(&uid).unwrap().iod;
    let found = locate(iod, &path.tag_path());
    let (row, location) = found.first().expect("defined there");
    (location.row.attribute_type.clone(), row.module.clone())
}

/// @req-3.8 @integration: The Type on the card depends on where the tag
/// sits.
#[test]
fn the_type_on_the_card_is_the_one_for_the_tags_location() {
    // Given an attribute that is Type 1 in one place and Type 3 in another:
    // Type of Patient ID, at the top level and in an Other Patient IDs item.
    let mut file = plan();
    put(&mut file.body, text(TYPE_OF_PATIENT_ID, b"CS", b"TEXT"));
    let other_ids = Element {
        tag: OTHER_PATIENT_IDS,
        vr: Vr::SQ,
        form: HeaderForm::Explicit32 { reserved: [0, 0] },
        length: Length::Undefined,
        value: Value::Sequence(Sequence {
            items: vec![Item {
                length: Length::Undefined,
                data_set: DataSet {
                    elements: vec![
                        text(PATIENT_ID, b"LO", b"OTHER-01"),
                        text(TYPE_OF_PATIENT_ID, b"CS", b"TEXT"),
                    ],
                },
                delimiter_length: Some(0),
            }],
            delimiter_length: Some(0),
        }),
        private_creator: None,
        offset: 0,
    };
    put(&mut file.body, other_ids);

    // When the user opens its info card in each location.
    let top = NodePath::top(
        Part::Body,
        index_of(&file.body, TYPE_OF_PATIENT_ID),
        TYPE_OF_PATIENT_ID,
    );
    let nested = NodePath::top(
        Part::Body,
        index_of(&file.body, OTHER_PATIENT_IDS),
        OTHER_PATIENT_IDS,
    )
    .item_at(0)
    .unwrap()
    .element_at(1, TYPE_OF_PATIENT_ID)
    .unwrap();
    let top_card = card_at(&file, &top);
    let nested_card = card_at(&file, &nested);

    // Then each card shows the Type for its own location.
    assert_eq!(top_card.type_chip().as_deref(), Some("Type 3 here"));
    assert_eq!(nested_card.type_chip().as_deref(), Some("Type 1 here"));
    for (card, path) in [(&top_card, &top), (&nested_card, &nested)] {
        let (attribute_type, module) = located(&file, path);
        let first = &card.placements[0];
        assert_eq!(first.attribute_type, attribute_type);
        assert_eq!(first.module, module);
        assert_eq!(card.module_text(), "Patient");
        assert_eq!(card.name, "Type of Patient ID");
    }
    assert_eq!(
        top_card.condition_text().as_deref(),
        Some("None. Type 3: optional.")
    );
    assert_eq!(
        nested_card.condition_text().as_deref(),
        Some("None. Type 1: must be present with a value.")
    );
    assert_eq!(
        nested_card.path,
        [
            "RT Plan",
            "Patient Module",
            "Other Patient IDs Sequence [1]",
            "Type of Patient ID"
        ]
    );
}

/// @req-3.8 @integration: The card shows allowed terms and the value's
/// state.
#[test]
fn the_card_lists_the_enumerated_values_and_checks_the_files_value() {
    let mut file = plan();
    let beam_item = NodePath::top(
        Part::Body,
        index_of(&file.body, BEAM_SEQUENCE),
        BEAM_SEQUENCE,
    )
    .item_at(0)
    .unwrap();
    let Some(item) = beam_item.item(&file) else {
        panic!("the first beam");
    };
    let beam_type = beam_item
        .element_at(index_of(&item.data_set, BEAM_TYPE), BEAM_TYPE)
        .unwrap();

    // When the user opens the info card of Beam Type.
    let card = card_at(&file, &beam_type);

    // Then the card lists the enumerated values.
    let terms: Vec<_> = card
        .terms
        .iter()
        .map(|t| (t.value.as_str(), t.kind))
        .collect();
    assert_eq!(
        terms,
        [
            ("STATIC", ValueKind::Enumerated),
            ("DYNAMIC", ValueKind::Enumerated)
        ]
    );
    // And it says whether this file's value is one of them.
    assert_eq!(card.state, ValueState::Present);
    assert_eq!(
        card.in_this_file(),
        "Present: STATIC is an enumerated value"
    );
    assert!(!card.state_warns());

    // The same file with another value says it is not.
    let at = ElementPath::nested(
        vec![PathStep {
            sequence: BEAM_SEQUENCE,
            item: 0,
        }],
        BEAM_TYPE,
    );
    file.set_value(&at, b"FOO".to_vec()).unwrap();
    let card = card_at(&file, &beam_type);
    assert_eq!(
        card.in_this_file(),
        "Present: FOO is not an enumerated value"
    );
    assert!(card.state_warns());

    // An attribute with no terms leaves the line out.
    let gantry = card_at(
        &file,
        &NodePath::top(
            Part::Body,
            index_of(&file.body, BEAM_SEQUENCE),
            BEAM_SEQUENCE,
        )
        .item_at(0)
        .unwrap()
        .element_at(index_of(&item_data(&file), 0x300A_0111), 0x300A_0111)
        .unwrap()
        .item_at(0)
        .unwrap()
        .element_at(index_of(&control_point(&file), 0x300A_011E), 0x300A_011E)
        .unwrap(),
    );
    assert!(gantry.terms.is_empty() && gantry.term_check.is_none());
    assert_eq!(gantry.in_this_file(), "Present");
}

fn item_data(file: &DicomFile) -> DataSet {
    let Value::Sequence(beams) = &file.body.get(BEAM_SEQUENCE).unwrap().value else {
        panic!("the beam sequence");
    };
    beams.items[0].data_set.clone()
}

fn control_point(file: &DicomFile) -> DataSet {
    let beam = item_data(file);
    let Value::Sequence(points) = &beam.get(0x300A_0111).unwrap().value else {
        panic!("the control point sequence");
    };
    points.items[0].data_set.clone()
}
