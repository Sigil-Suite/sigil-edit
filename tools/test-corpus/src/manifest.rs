// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The manifest: each corpus file's expected answers.

use serde::{Deserialize, Serialize};

use crate::broken::Failure;
use crate::objects::ObjectKind;

/// `tag` written as PS3.6 writes it, `(gggg,eeee)`, upper case.
pub fn tag_text(tag: u32) -> String {
    format!("({:04X},{:04X})", tag >> 16, tag & 0xFFFF)
}

/// What a reference's UID identifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    /// A study: its Study Instance UID.
    Study,
    /// A series: its Series Instance UID.
    Series,
    /// An instance: its SOP Instance UID.
    SopInstance,
    /// A frame of reference: its Frame of Reference UID.
    FrameOfReference,
}

/// A reference a file holds to another object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    /// The tags from the top-level data set to the attribute holding the
    /// UID, outermost first, as `(gggg,eeee)`. Paths carry no item index.
    pub path: Vec<String>,
    /// What the UID identifies.
    pub target: Target,
    /// The referenced UID.
    pub uid: String,
}

/// A finding a validator should report for a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The failure.
    pub kind: Failure,
    /// The tags from the top-level data set to the attribute at fault,
    /// outermost first, as `(gggg,eeee)`.
    pub path: Vec<String>,
}

/// One corpus file's expected answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The file's path in the corpus, with `/` separators, such as
    /// `good/ct-1.dcm`.
    pub file: String,
    /// The kind of object.
    pub object: ObjectKind,
    /// `good`, `deflated`, or the name of the failure the file holds.
    pub variant: String,
    /// The SOP Class UID.
    pub sop_class_uid: String,
    /// The Transfer Syntax UID.
    pub transfer_syntax: String,
    /// The Patient ID (a patient has no UID).
    pub patient_id: String,
    /// The Study Instance UID.
    pub study_instance_uid: String,
    /// The Series Instance UID.
    pub series_instance_uid: String,
    /// The SOP Instance UID.
    pub sop_instance_uid: String,
    /// The top-level Frame of Reference UID, when the object has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_of_reference_uid: Option<String>,
    /// The references the file holds.
    pub references: Vec<Reference>,
    /// The findings a validator should report: none for a known-good file,
    /// exactly one for a broken one.
    pub findings: Vec<Finding>,
}

/// The expected answers for every file of a corpus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The seed the corpus was generated from.
    pub seed: u64,
    /// One entry per file, in the corpus's order.
    pub files: Vec<Entry>,
}

impl Manifest {
    /// The manifest as pretty-printed JSON, with a final newline.
    pub fn to_json(&self) -> String {
        let mut json = serde_json::to_string_pretty(self).expect("a manifest serializes");
        json.push('\n');
        json
    }

    /// Reads a manifest written by [`Manifest::to_json`].
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// The entry for the file at `file`.
    pub fn entry(&self, file: &str) -> Option<&Entry> {
        self.files.iter().find(|e| e.file == file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_written_upper_case_in_parentheses() {
        assert_eq!(tag_text(0x300C_0060), "(300C,0060)");
        assert_eq!(tag_text(0x0008_0005), "(0008,0005)");
    }

    #[test]
    fn a_manifest_reads_back_what_it_writes() {
        let manifest = crate::generate(crate::DEFAULT_SEED).manifest;
        let json = manifest.to_json();
        assert!(json.ends_with("}\n"));
        assert_eq!(Manifest::from_json(&json).unwrap(), manifest);
        assert!(json.contains("\"target\": \"frame_of_reference\""));
        assert!(json.contains("\"kind\": \"unresolved_reference\""));
        assert!(json.contains("\"object\": \"ENHANCED_MR\""));
    }
}
