// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! End-to-end timing of a typical session's header load (requirement 2.6):
//! the user opens the folder of one patient with a planning CT, 12 CBCTs
//! and several RT Structure Sets, Plans and Doses, 2,500 files of 512 × 512
//! images, about 1.3 GB.
//!
//! The test reports how long the headers took and passes whatever the time:
//! the pilot gate's test of the 5 s target is
//! `pilot_gate::e2e_gate_session_headers_load_under_5_s` (SE-74). It is not in the
//! pull-request gate. Run it by hand with
//! `cargo test -p sigiledit --release --test e2e -- --include-ignored open_session::`.

use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use sigiledit::links::NoLinks;
use sigiledit::session::{Loader, NoPicker, Opener};
use sigiledit::settings::SharedSettings;
use slint::ComponentHandle;
use test_corpus::{DEFAULT_SEED, SessionSpec};

/// A folder for the session, removed when dropped.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "e2e"]
fn typical_session_headers_load() {
    let dir =
        TempDir(std::env::temp_dir().join(format!("sigiledit-e2e-session-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    let spec = SessionSpec::TYPICAL;
    let written = test_corpus::write_files(test_corpus::session_files(DEFAULT_SEED, &spec), &dir.0)
        .expect("the session is written");
    assert_eq!(written, 2_500);

    i_slint_backend_testing::init_no_event_loop();
    let session = sigiledit::build_session(
        SharedSettings::load(None),
        Opener {
            picker: Rc::new(NoPicker),
            loader: Loader::Inline,
            links: Rc::new(NoLinks),
            disk: Rc::new(sigiledit::disk::StdDisk),
        },
    )
    .expect("the window opens");
    session.window().show().expect("the window shows");

    let start = Instant::now();
    session.open_paths(vec![dir.0.clone()]);
    let elapsed = start.elapsed();

    assert_eq!(session.workspace().files().len(), 2_500);
    assert_eq!(
        session.window().get_status_left(),
        "1 patient · 1 study · 41 series · 2,500 instances"
    );
    // Nothing was skipped, so the Files skipped dialog was never filled in.
    assert_eq!(session.window().get_skipped_title(), "");
    // Written straight to stderr, which libtest does not capture, so the
    // time shows in the pipeline's log.
    let _ = std::io::stderr()
        .write_all(format!("Opened 2,500 headers in {:.2} s\n", elapsed.as_secs_f64()).as_bytes());
}
