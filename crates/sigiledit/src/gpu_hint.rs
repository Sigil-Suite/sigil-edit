// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Asks Windows' graphics drivers to run `sigiledit.exe` on the
//! high-performance GPU of a machine with an integrated and a discrete one
//! (bug 750: femtovg's OpenGL lags on an integrated GPU's driver).
//!
//! The NVIDIA (Optimus) and AMD (PowerXpress) drivers look for these two
//! exported variables in the process's executable when it starts, and pick
//! the discrete GPU when one is 1. The user's own choice in Windows'
//! Settings › System › Display › Graphics always wins over them. They must
//! be exported from the `.exe` itself, not from a DLL: `build.rs` passes
//! `/EXPORT` for each to the linker, which otherwise drops them, and
//! `ci/windows/check-exports.ps1` checks the built executable.

// The drivers read these names and nothing else.
#![allow(non_upper_case_globals)]
// `#[unsafe(no_mangle)]` is the one unsafe attribute here: the drivers find
// the variables by their unmangled names. Nothing reads them in Rust.
#![allow(unsafe_code)]

/// Read by NVIDIA's Optimus driver: 1 asks for the discrete GPU.
#[unsafe(no_mangle)]
pub static NvOptimusEnablement: u32 = 1;

/// Read by AMD's PowerXpress driver: 1 asks for the discrete GPU.
#[unsafe(no_mangle)]
pub static AmdPowerXpressRequestHighPerformance: i32 = 1;
