// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The failures a broken file holds, each one change to a copy of its
//! known-good model.

use serde::{Deserialize, Serialize};

use crate::encode::{Element, Object, Value};
use crate::manifest::{Finding, Reference, tag_text};
use crate::objects::ObjectKind;

/// (0008,0005) Specific Character Set.
const SPECIFIC_CHARACTER_SET: u32 = 0x0008_0005;
/// (0008,0020) Study Date, Type 2 in General Study.
const STUDY_DATE: u32 = 0x0008_0020;
/// (0008,0060) Modality, Type 1 in General Series and RT Series.
const MODALITY: u32 = 0x0008_0060;
/// (0008,0090) Referring Physician's Name, Type 2 in General Study.
const REFERRING_PHYSICIANS_NAME: u32 = 0x0008_0090;
/// (0008,0030) Study Time, Type 2 in General Study, VM 1.
const STUDY_TIME: u32 = 0x0008_0030;
/// (0010,0040) Patient's Sex, Type 2 in Patient, Enumerated Values M, F
/// and O.
const PATIENTS_SEX: u32 = 0x0010_0040;
/// (300A,00B0) Beam Sequence.
const BEAMS: u32 = 0x300A_00B0;
/// (300A,010E) Final Cumulative Meterset Weight, Type 1C in a beam:
/// required when a control point has a Cumulative Meterset Weight, as the
/// corpus's do. (Gantry Angle's rule is not checkable.)
const FINAL_METERSET_WEIGHT: u32 = 0x300A_010E;

/// The value the `invalid_vr_value` failure writes in Study Date: a date in
/// the wrong form for DA.
pub const INVALID_DATE: &str = "2026-01-01";
/// The Specific Character Set the `unknown_charset` failure writes: no term
/// of PS3.3 Tables C.12-2 to C.12-5.
pub const UNKNOWN_CHARACTER_SET: &str = "ISO_IR 999";
/// The value the `wrong_vm` failure writes in Study Time: two times, each a
/// valid TM, where the VM is 1.
pub const TWO_TIMES: &str = "120000\\130000";
/// The value the `not_enumerated` failure writes in Patient's Sex: not one
/// of its Enumerated Values M, F and O.
pub const NOT_A_SEX: &str = "X";

/// A failure a broken file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Failure {
    /// Modality (0008,0060), Type 1, removed.
    #[serde(rename = "missing_type1")]
    MissingType1,
    /// Modality (0008,0060), Type 1, present with an empty value.
    #[serde(rename = "empty_type1")]
    EmptyType1,
    /// Referring Physician's Name (0008,0090), Type 2, removed.
    #[serde(rename = "missing_type2")]
    MissingType2,
    /// Study Date (0008,0020) set to a value invalid for DA.
    #[serde(rename = "invalid_vr_value")]
    InvalidVrValue,
    /// The object's first reference set to a UID that is in no corpus file.
    #[serde(rename = "unresolved_reference")]
    UnresolvedReference,
    /// Specific Character Set (0008,0005) set to an unknown term.
    #[serde(rename = "unknown_charset")]
    UnknownCharset,
    /// Final Cumulative Meterset Weight (300A,010E), Type 1C and required
    /// while the control points have a Cumulative Meterset Weight, removed
    /// from the first beam.
    #[serde(rename = "missing_type1c")]
    MissingType1c,
    /// Study Time (0008,0030), VM 1, given two values.
    #[serde(rename = "wrong_vm")]
    WrongVm,
    /// Patient's Sex (0010,0040) set to a value outside its Enumerated
    /// Values.
    #[serde(rename = "not_enumerated")]
    NotEnumerated,
}

impl Failure {
    /// Every failure, in the corpus's order.
    pub const ALL: [Failure; 9] = [
        Failure::MissingType1,
        Failure::EmptyType1,
        Failure::MissingType2,
        Failure::InvalidVrValue,
        Failure::UnresolvedReference,
        Failure::UnknownCharset,
        Failure::MissingType1c,
        Failure::WrongVm,
        Failure::NotEnumerated,
    ];

    /// The failure's name in the manifest and in file paths.
    pub fn name(self) -> &'static str {
        match self {
            Failure::MissingType1 => "missing_type1",
            Failure::EmptyType1 => "empty_type1",
            Failure::MissingType2 => "missing_type2",
            Failure::InvalidVrValue => "invalid_vr_value",
            Failure::UnresolvedReference => "unresolved_reference",
            Failure::UnknownCharset => "unknown_charset",
            Failure::MissingType1c => "missing_type1c",
            Failure::WrongVm => "wrong_vm",
            Failure::NotEnumerated => "not_enumerated",
        }
    }

    /// Whether an object of `kind` can hold this failure: a broken reference
    /// needs an object that holds a SOP Instance or Series reference, which
    /// the Spatial Registration, whose references are all to Frames of
    /// Reference, does not; a missing Final Cumulative Meterset Weight
    /// needs an RT Plan.
    pub fn applies_to(self, kind: ObjectKind) -> bool {
        match self {
            Failure::UnresolvedReference => kind.holds_references() && kind != ObjectKind::Reg,
            Failure::MissingType1c => kind == ObjectKind::RtPlan,
            _ => true,
        }
    }
}

fn set_text(object: &mut Object, tag: u32, text: &str) {
    let element = object
        .elements
        .iter_mut()
        .find(|e| e.tag == tag)
        .unwrap_or_else(|| panic!("no {} to change", tag_text(tag)));
    element.value = Value::Text(text.to_owned());
}

/// The items of the sequence `tag` among `elements`.
fn items_of(elements: &mut [Element], tag: u32) -> &mut Vec<crate::encode::Item> {
    let element = elements
        .iter_mut()
        .find(|e| e.tag == tag)
        .unwrap_or_else(|| panic!("no {} to change", tag_text(tag)));
    match &mut element.value {
        Value::Sequence { items, .. } => items,
        _ => panic!("{} is not a sequence", tag_text(tag)),
    }
}

fn remove(object: &mut Object, tag: u32) {
    let before = object.elements.len();
    object.elements.retain(|e| e.tag != tag);
    assert_eq!(object.elements.len(), before - 1, "{}", tag_text(tag));
}

/// Replaces the first element at `path` whose text is `old` with `new`,
/// looking through every item of each sequence on the way, in order.
fn replace_uid(elements: &mut [Element], path: &[u32], old: &str, new: &str) -> bool {
    let Some((&tag, rest)) = path.split_first() else {
        return false;
    };
    for element in elements.iter_mut().filter(|e| e.tag == tag) {
        if rest.is_empty() {
            if element.as_text() == Some(old) {
                element.value = Value::Text(new.to_owned());
                return true;
            }
        } else if let Value::Sequence { items, .. } = &mut element.value {
            for item in items {
                if replace_uid(&mut item.elements, rest, old, new) {
                    return true;
                }
            }
        }
    }
    false
}

/// The tags of a manifest path.
pub(crate) fn path_tags(path: &[String]) -> Vec<u32> {
    path.iter()
        .map(|text| {
            sigiledit_standard::vr::parse_tag(text).unwrap_or_else(|| panic!("a tag: {text}"))
        })
        .collect()
}

/// Applies `failure` to `object` and its `references`, the copies of a
/// known-good file's, and gives the one finding it makes. `dangling` is the
/// UID a broken reference takes, which must be in no corpus file.
pub(crate) fn apply(
    failure: Failure,
    object: &mut Object,
    references: &mut [Reference],
    dangling: &str,
) -> Finding {
    let at = |tag| Finding {
        kind: failure,
        path: vec![tag_text(tag)],
    };
    match failure {
        Failure::MissingType1 => {
            remove(object, MODALITY);
            at(MODALITY)
        }
        Failure::EmptyType1 => {
            set_text(object, MODALITY, "");
            at(MODALITY)
        }
        Failure::MissingType2 => {
            remove(object, REFERRING_PHYSICIANS_NAME);
            at(REFERRING_PHYSICIANS_NAME)
        }
        Failure::InvalidVrValue => {
            set_text(object, STUDY_DATE, INVALID_DATE);
            at(STUDY_DATE)
        }
        Failure::UnknownCharset => {
            set_text(object, SPECIFIC_CHARACTER_SET, UNKNOWN_CHARACTER_SET);
            at(SPECIFIC_CHARACTER_SET)
        }
        Failure::MissingType1c => {
            let beam = &mut items_of(&mut object.elements, BEAMS)[0];
            let before = beam.elements.len();
            beam.elements.retain(|e| e.tag != FINAL_METERSET_WEIGHT);
            assert_eq!(
                beam.elements.len(),
                before - 1,
                "a Final Cumulative Meterset Weight"
            );
            Finding {
                kind: failure,
                path: [BEAMS, FINAL_METERSET_WEIGHT]
                    .iter()
                    .map(|&tag| tag_text(tag))
                    .collect(),
            }
        }
        Failure::WrongVm => {
            set_text(object, STUDY_TIME, TWO_TIMES);
            at(STUDY_TIME)
        }
        Failure::NotEnumerated => {
            set_text(object, PATIENTS_SEX, NOT_A_SEX);
            at(PATIENTS_SEX)
        }
        Failure::UnresolvedReference => {
            let reference = references
                .first_mut()
                .expect("an object that holds references");
            let tags = path_tags(&reference.path);
            assert!(
                replace_uid(&mut object.elements, &tags, &reference.uid, dangling),
                "the reference {:?} is in the model",
                reference.path
            );
            reference.uid = dangling.to_owned();
            Finding {
                kind: failure,
                path: reference.path.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_have_the_names_the_manifest_uses() {
        for failure in Failure::ALL {
            let json = serde_json::to_string(&failure).unwrap();
            assert_eq!(json, format!("\"{}\"", failure.name()));
        }
    }

    #[test]
    fn only_objects_that_hold_followed_references_can_break_one() {
        for kind in ObjectKind::ALL {
            let applicable: Vec<Failure> = Failure::ALL
                .iter()
                .copied()
                .filter(|f| f.applies_to(kind))
                .collect();
            let reference = kind.holds_references() && kind != ObjectKind::Reg;
            assert_eq!(
                applicable.contains(&Failure::UnresolvedReference),
                reference,
                "{kind:?}"
            );
            assert_eq!(
                applicable.contains(&Failure::MissingType1c),
                kind == ObjectKind::RtPlan
            );
            let expected = 7 + usize::from(reference) + usize::from(kind == ObjectKind::RtPlan);
            assert_eq!(applicable.len(), expected, "{kind:?}");
        }
        // The Spatial Registration holds Frame of Reference references only.
        assert!(!Failure::UnresolvedReference.applies_to(ObjectKind::Reg));
    }

    /// The good RT Plan's model, and what `failure` makes of a copy of it.
    fn plan_and(failure: Failure) -> (Object, Object, Finding) {
        let corpus_plan = crate::objects::build(&mut crate::rng::Rng::new(crate::DEFAULT_SEED))
            .into_iter()
            .find(|i| i.kind == ObjectKind::RtPlan)
            .unwrap();
        let mut broken = corpus_plan.model.clone();
        let mut references = corpus_plan.references.clone();
        let finding = apply(failure, &mut broken, &mut references, "2.25.9");
        (corpus_plan.model, broken, finding)
    }

    /// The top-level elements of `object` that differ from `good`'s, by tag.
    fn changed(good: &Object, object: &Object) -> Vec<u32> {
        let mut tags: Vec<u32> = good
            .elements
            .iter()
            .chain(&object.elements)
            .map(|e| e.tag)
            .collect();
        tags.sort_unstable();
        tags.dedup();
        tags.into_iter()
            .filter(|&tag| {
                let a: Vec<_> = good.elements.iter().filter(|e| e.tag == tag).collect();
                let b: Vec<_> = object.elements.iter().filter(|e| e.tag == tag).collect();
                a != b
            })
            .collect()
    }

    #[test]
    fn a_missing_final_meterset_weight_changes_only_the_first_beam() {
        let (mut good, mut broken, finding) = plan_and(Failure::MissingType1c);
        assert_eq!(finding.path, ["(300A,00B0)", "(300A,010E)"]);
        assert_eq!(changed(&good, &broken), [BEAMS]);
        let beams = |object: &mut Object| items_of(&mut object.elements, BEAMS).clone();
        let (good_beams, broken_beams) = (beams(&mut good), beams(&mut broken));
        assert_eq!(good_beams[1], broken_beams[1], "the second beam");
        let mut expected = good_beams[0].elements.clone();
        expected.retain(|e| e.tag != FINAL_METERSET_WEIGHT);
        assert_eq!(broken_beams[0].elements, expected);
        assert_eq!(good_beams[0].elements.len(), expected.len() + 1);
    }

    #[test]
    fn a_wrong_vm_and_a_value_not_enumerated_change_only_their_element() {
        let (good, broken, finding) = plan_and(Failure::WrongVm);
        assert_eq!(finding.path, ["(0008,0030)"]);
        assert_eq!(changed(&good, &broken), [STUDY_TIME]);
        assert_eq!(broken.text(STUDY_TIME), Some(TWO_TIMES));
        assert_eq!(TWO_TIMES.split('\\').count(), 2);

        let (good, broken, finding) = plan_and(Failure::NotEnumerated);
        assert_eq!(finding.path, ["(0010,0040)"]);
        assert_eq!(changed(&good, &broken), [PATIENTS_SEX]);
        assert_eq!(broken.text(PATIENTS_SEX), Some(NOT_A_SEX));
    }

    /// The rows of `tag` at the top level of the IOD `iod`, in any module.
    fn types_at_top(iod: &str, tag: u32) -> Vec<String> {
        sigiledit_standard::attributes_at(iod, &[])
            .into_iter()
            .filter(|(_, l)| sigiledit_standard::vr::parse_tag(&l.row.tag) == Some(tag))
            .map(|(_, l)| l.row.attribute_type.clone())
            .collect()
    }

    // The new failures break the rule they are named for, as the bundled
    // standard has it.
    #[test]
    fn the_new_failures_break_the_rules_they_are_named_for() {
        // Study Time is Type 2, VM 1, in every object's model.
        for kind in ObjectKind::ALL {
            let iod = &sigiledit_standard::sop_class(kind.sop_class_uid())
                .unwrap()
                .iod;
            assert_eq!(types_at_top(iod, STUDY_TIME), ["2"], "{kind:?}");
        }
        assert_eq!(sigiledit_standard::element(STUDY_TIME).unwrap().vm, "1");
        // Patient's Sex has Enumerated Values in the Patient Module's table,
        // and X is not one of them.
        let (_, location) = sigiledit_standard::attributes_at("A.20.3-1", &[])
            .into_iter()
            .find(|(iod, l)| {
                iod.module == "Patient"
                    && sigiledit_standard::vr::parse_tag(&l.row.tag) == Some(PATIENTS_SEX)
            })
            .unwrap();
        let values = sigiledit_standard::values_at(&location);
        assert!(!values.is_empty());
        assert!(
            values
                .iter()
                .all(|v| v.kind == sigiledit_standard::ValueKind::Enumerated)
        );
        assert!(values.iter().all(|v| v.value != NOT_A_SEX));
        // Final Cumulative Meterset Weight in a beam is 1C, with a coded
        // rule.
        let located = sigiledit_standard::locate("A.20.3-1", &[BEAMS, FINAL_METERSET_WEIGHT]);
        let (_, location) = located.first().unwrap();
        assert_eq!(location.row.attribute_type, "1C");
        let rule = sigiledit_standard::condition_rule(&location.row.xml_id).unwrap();
        assert_eq!(
            rule.status,
            sigiledit_standard::schema::ConditionStatus::Coded
        );
    }

    #[test]
    fn a_broken_reference_replaces_only_the_first_match() {
        use crate::encode::{Item, LengthForm};
        let registration = |uid: &str| Item {
            elements: vec![Element::text(0x0020_0052, "UI", uid)],
            length: LengthForm::Defined,
        };
        let mut object = Object {
            elements: vec![Element {
                tag: 0x0070_0308,
                vr: "SQ",
                value: Value::Sequence {
                    items: vec![registration("2.25.1"), registration("2.25.2")],
                    length: LengthForm::Defined,
                },
            }],
        };
        let path = vec!["(0070,0308)".to_owned(), "(0020,0052)".to_owned()];
        let mut references = vec![Reference {
            path: path.clone(),
            target: crate::manifest::Target::FrameOfReference,
            uid: "2.25.2".to_owned(),
        }];
        let finding = apply(
            Failure::UnresolvedReference,
            &mut object,
            &mut references,
            "2.25.9",
        );
        assert_eq!(finding.path, path);
        assert_eq!(references[0].uid, "2.25.9");
        let Value::Sequence { items, .. } = &object.elements[0].value else {
            unreachable!()
        };
        assert_eq!(items[0].elements[0].as_text(), Some("2.25.1"));
        assert_eq!(items[1].elements[0].as_text(), Some("2.25.9"));
    }
}
