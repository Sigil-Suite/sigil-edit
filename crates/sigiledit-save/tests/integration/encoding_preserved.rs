// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Integration test for requirement 8.2 (#575), on a real folder: a
//! compressed image whose pixels were decoded for display keeps its
//! transfer syntax and its Pixel Data bytes through a save.

use std::path::PathBuf;

use sigiledit_dicom::{LoadMode, Value};
use sigiledit_model::pixels::load_series;
use sigiledit_model::{CommandKind, Edit, ElementPath, Source, StdFs, Workspace};
use sigiledit_save::{SaveOptions, StdSaveFs, execute, plan};
use test_corpus::codecs::{FrameLayout, JPEG_2000_LOSSLESS, codec_image, fixture};
use test_corpus::write_files;

/// (0010,0010) Patient's Name.
const PATIENT_NAME: u32 = 0x0010_0010;

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sigiledit-encoding-preserved-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(std::fs::canonicalize(&dir).unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The Transfer Syntax UID of `bytes` and its bytes from Pixel Data on.
fn encoding(bytes: &[u8]) -> (String, Vec<u8>) {
    let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
    let offset = file.pixel_data.unwrap().offset.unwrap() as usize;
    (file.transfer_syntax.uid, bytes[offset..].to_vec())
}

fn patient_name(bytes: &[u8]) -> String {
    let file = sigiledit_dicom::parse_bytes(bytes, LoadMode::HeaderFirst).unwrap();
    match &file.body.get(PATIENT_NAME).unwrap().value {
        Value::Bytes(bytes) => String::from_utf8_lossy(bytes).trim_end().to_owned(),
        _ => panic!("a value"),
    }
}

// @req-8.2 @integration
// Scenario: Transfer syntax and compressed pixels pass through a save
//   Given a JPEG 2000 compressed image
//   When the user edits Patient Name and saves
//   Then the Transfer Syntax UID is unchanged
//   And the Pixel Data bytes are identical to the original
#[test]
fn transfer_syntax_and_compressed_pixels_pass_through_a_save() {
    let dir = TempDir::new("j2k");
    let image = codec_image(fixture("j2k-16"), 2, FrameLayout::OffsetTable);
    write_files([image.clone()], &dir.0).unwrap();
    let target = dir.0.join("codecs").join("j2k-16.dcm");
    let mut workspace = Workspace::new();
    workspace.open(std::slice::from_ref(&dir.0), &StdFs);
    let id = workspace.files()[0].id;

    // Opened in the graphics view: its pixels decoded for display.
    let pixels = load_series(&workspace, &[id], &StdFs, &mut |_, _| {}).unwrap();
    assert_eq!(pixels.frame_count(), 2);

    workspace
        .apply(
            CommandKind::SetValue,
            vec![Edit::set_value(
                id,
                ElementPath::top(PATIENT_NAME),
                "EDITED^NAME",
            )],
            Source::User,
        )
        .unwrap();
    let planned = plan(&workspace, &SaveOptions::new("2026-12-10"), &StdSaveFs);
    assert!(planned.can_execute());
    execute(&planned, &workspace, &StdSaveFs, None).unwrap();

    let saved = std::fs::read(&target).unwrap();
    assert_eq!(patient_name(&saved), "EDITED^NAME");
    let (uid, pixel_data) = encoding(&saved);
    let (original_uid, original_pixel_data) = encoding(&image.bytes);
    assert_eq!(uid, JPEG_2000_LOSSLESS);
    assert_eq!(uid, original_uid);
    assert_eq!(pixel_data, original_pixel_data);
}
