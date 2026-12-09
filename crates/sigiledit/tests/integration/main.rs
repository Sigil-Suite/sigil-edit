// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The integration tests of `sigiledit`, as one test binary: each module holds
//! the tests of one area, so the app is linked once, not once per area. A
//! module is added here when its file is.
//!
//! `integration_compliance_background.rs` stays a binary of its own: it runs
//! Slint's event loop, which a process can start only once
//! (`i_slint_backend_testing::init_integration_test_with_system_time`), and
//! whose proxy would carry other tests' background work to its thread.

mod plan_scope;
mod recovery;
mod web_save;
