// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The integration tests of `sigiledit-save`, as one test binary: each module holds
//! the tests of one area, so the crate and its dependencies are linked
//! once, not once per area. A module is added here when its file is.

mod all_or_nothing;
mod change_log;
mod compliance_save;
mod dry_run;
mod encoding_preserved;
mod fix;
mod rebuild_dicomdir;
mod save_in_place;
mod uid_choice;
mod write_copies;
