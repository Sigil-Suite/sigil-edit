// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The integration tests of `sigiledit-model`, as one test binary: each module holds
//! the tests of one area, so the crate and its dependencies are linked
//! once, not once per area. A module is added here when its file is.

mod add_element;
mod add_missing;
mod charset;
mod compliance;
mod contours;
mod deidentify;
mod dose;
mod edits;
mod find;
mod follow_uid;
mod media_storage;
mod native_slices;
mod one_tag_edit;
mod open;
mod paste;
mod patient_tree;
mod pixels;
mod private_tags;
mod references;
mod reformats;
mod regenerate_uids;
mod tag_card;
