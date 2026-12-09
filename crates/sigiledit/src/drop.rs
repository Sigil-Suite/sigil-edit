// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Files and folders dropped onto the window (desktop builds).
//!
//! Slint does not report drops from outside the app, so they are read from
//! winit's window events, which give one event per dropped path. The paths
//! of one drop are gathered in a [`DropBatch`] and opened together once the
//! events stop, so a drop of several files is one open and at most one
//! Files skipped dialog.

use std::path::PathBuf;

/// The paths of one drop, gathered as their events arrive.
#[derive(Debug, Default)]
pub struct DropBatch {
    paths: Vec<PathBuf>,
}

impl DropBatch {
    /// Adds a dropped path. Returns whether it starts a new batch, which
    /// is when the caller schedules [`DropBatch::take`].
    pub fn push(&mut self, path: PathBuf) -> bool {
        self.paths.push(path);
        self.paths.len() == 1
    }

    /// The batch's paths in the order dropped, leaving it empty for the
    /// next drop.
    pub fn take(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.paths)
    }
}

/// Opens what is dropped onto `window` with `open`. Does nothing on a
/// backend other than winit, such as the headless testing backend.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn connect(window: &crate::ui::AppWindow, open: impl Fn(Vec<PathBuf>) + 'static) {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use slint::ComponentHandle;
    use slint::winit_030::winit::event::WindowEvent;
    use slint::winit_030::{EventResult, WinitWindowAccessor};

    let batch = Rc::new(RefCell::new(DropBatch::default()));
    let open = Rc::new(open);
    window.window().on_winit_window_event(move |_, event| {
        if let WindowEvent::DroppedFile(path) = event
            && batch.borrow_mut().push(path.clone())
        {
            // winit sends a drop's paths one after another; the timer fires
            // once they are all in.
            let batch = batch.clone();
            let open = open.clone();
            slint::Timer::single_shot(Duration::ZERO, move || {
                let paths = batch.borrow_mut().take();
                open(paths);
            });
        }
        EventResult::Propagate
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paths_of_one_drop_are_opened_together() {
        let mut batch = DropBatch::default();
        assert!(batch.push(PathBuf::from("/a")));
        assert!(!batch.push(PathBuf::from("/b")));
        assert!(!batch.push(PathBuf::from("/c")));
        assert_eq!(batch.take(), ["/a", "/b", "/c"].map(PathBuf::from).to_vec());

        // The next drop starts a new batch.
        assert!(batch.push(PathBuf::from("/d")));
        assert_eq!(batch.take(), [PathBuf::from("/d")]);
        assert!(batch.take().is_empty());
    }
}
