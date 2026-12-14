// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every renderer on the software adapter renders with one device for the
//! process (bug 993): WARP, Windows' software adapter, faulted in its own
//! worker threads when several of its devices drew at once, which ended the
//! `sigiledit` integration test binary with STATUS_ACCESS_VIOLATION. Not
//! run (it says so) where there is no software adapter, as on macOS.

use std::sync::{PoisonError, RwLock, RwLockReadGuard};

use sigiledit_render::{DrrParams, RenderError, Renderer, RendererOptions, VolumeData};

/// Held by each test here, and by the one that destroys the shared device
/// alone, so no other draws on it while it is lost.
static SHARED_DEVICE: RwLock<()> = RwLock::new(());

/// Held while a test draws on the shared device.
fn drawing() -> RwLockReadGuard<'static, ()> {
    SHARED_DEVICE.read().unwrap_or_else(PoisonError::into_inner)
}

/// A renderer on the software adapter; `None` (the test not run) where
/// there is none.
fn software() -> Option<Renderer> {
    match Renderer::new(RendererOptions {
        prefer_software: true,
    }) {
        Ok(renderer) => {
            assert!(renderer.is_software(), "{:?}", renderer.adapter());
            Some(renderer)
        }
        Err(RenderError::NoAdapter) => {
            eprintln!("not run: no software adapter on this machine");
            None
        }
        Err(error) => panic!("no renderer: {error}"),
    }
}

/// An 8 × 8 × 8 volume of `value`s and a bone core.
fn volume(value: f32) -> VolumeData {
    let values = (0..512)
        .map(|i| {
            let (x, y) = (i % 8, (i / 8) % 8);
            if (2..6).contains(&x) && (2..6).contains(&y) {
                1200.0
            } else {
                value
            }
        })
        .collect();
    VolumeData {
        size: [8, 8, 8],
        values,
    }
}

/// Rays straight down through the volume, one a voxel.
fn params() -> DrrParams {
    DrrParams {
        source: [3.5, 3.5, -1000.0],
        base: [-0.5, -0.5, 8.0],
        across: [1.0, 0.0, 0.0],
        down: [0.0, 1.0, 0.0],
        plane: [-4.0, 1.0, -4.0, 1.0],
        sad: 1008.0,
        near: 999.0,
        step: 0.5,
        count: 20,
        hu_min: -100.0,
        hu_max: 3000.0,
        gain: 0.05,
        offset: 0.0,
    }
}

// A texture uploaded by one renderer on the software adapter draws in
// another's DRR, as it can only on the device that made it.
#[test]
fn renderers_on_the_software_adapter_share_one_device() {
    let _drawing = drawing();
    let (Some(first), Some(second)) = (software(), software()) else {
        return;
    };
    let texture = first.upload_volume(&volume(40.0)).expect("uploaded");
    let by_first = first.render_drr(&texture, &params(), 8, 8).expect("drawn");
    let by_second = second
        .render_drr(&texture, &params(), 8, 8)
        .expect("the second renderer draws the first's texture");
    assert_eq!(by_second, by_first);
}

// Several renderers on the software adapter, each on a thread of its own,
// draw at the same time, as the app's tests' sessions do, and the process
// lives: with a device each, WARP's worker threads faulted in most runs.
#[test]
fn several_renderers_on_the_software_adapter_draw_at_once() {
    let _drawing = drawing();
    const THREADS: usize = 8;
    const DRAWS: usize = 40;
    let renderers: Vec<Renderer> = (0..THREADS).map_while(|_| software()).collect();
    if renderers.len() < THREADS {
        return;
    }
    let images = std::thread::scope(|scope| {
        let drawing: Vec<_> = renderers
            .iter()
            .enumerate()
            .map(|(index, renderer)| {
                scope.spawn(move || {
                    let volume = volume(index as f32 * 10.0);
                    let texture = renderer.upload_volume(&volume).expect("uploaded");
                    (0..DRAWS)
                        .map(|_| renderer.render_drr(&texture, &params(), 32, 32))
                        .collect::<Result<Vec<_>, _>>()
                        .expect("drawn")
                })
            })
            .collect();
        drawing
            .into_iter()
            .map(|thread| thread.join().expect("the thread ends"))
            .collect::<Vec<_>>()
    });
    // Each thread's draws are of its own volume, the same each time.
    for (index, draws) in images.iter().enumerate() {
        assert!(
            draws.iter().all(|image| *image == draws[0]),
            "thread {index}"
        );
    }
    assert_ne!(images[0][0], images[THREADS - 1][0], "each its own volume");
}

// A shared software device that is lost, as one destroyed is, is not given
// to the renderers made after it: the next has a new device, which draws.
#[test]
fn a_lost_software_device_is_not_reused() {
    let _alone = SHARED_DEVICE
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let Some(first) = software() else {
        return;
    };
    let texture = first.upload_volume(&volume(40.0)).expect("uploaded");
    first.destroy_device();
    assert!(
        first.render_drr(&texture, &params(), 8, 8).is_err(),
        "a destroyed device does not draw"
    );
    let second = software().expect("a software adapter, as before");
    let texture = second.upload_volume(&volume(40.0)).expect("uploaded");
    second
        .render_drr(&texture, &params(), 8, 8)
        .expect("the second renderer draws on a new device");
}
