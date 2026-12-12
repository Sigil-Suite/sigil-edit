// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The end-to-end tests of `sigiledit-render`, as one test binary: each
//! module holds the tests of one area. A module is added here when its file
//! is.
//!
//! The `smoke_` tests run by default; every other test is marked
//! `#[ignore = "e2e"]` (`tools/repo-rules`).
//!
//! They render on the desktop's adapters, so the web build has none.

#[cfg(not(target_arch = "wasm32"))]
mod drr;
#[cfg(not(target_arch = "wasm32"))]
mod slab;
#[cfg(not(target_arch = "wasm32"))]
mod smoke_slice;
#[cfg(not(target_arch = "wasm32"))]
mod smoke_view_marks;
#[cfg(not(target_arch = "wasm32"))]
mod view;
