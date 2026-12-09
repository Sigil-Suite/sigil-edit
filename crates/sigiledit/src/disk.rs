// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Where a session's files are: the disk on the desktop ([`StdDisk`]), and
//! the folders the user picked in the browser in the web build
//! ([`crate::web_fs::WebVolume`]). Both builds open and save through the
//! same seams, [`FileSource`] and [`SaveFs`], so there is one save path;
//! the only step the web build adds is [`Disk::persist`], which writes a
//! finished save from memory to the user's folders.

use std::sync::Arc;

use sigiledit_model::{FileSource, StdFs};
use sigiledit_save::{SaveFs, StdSaveFs};

/// Called with `Ok` once a save is lasting, or with why it is not, when
/// nothing of it was kept.
pub type Persisted = Box<dyn FnOnce(Result<(), String>)>;

/// Where a session opens and saves its files.
pub trait Disk {
    /// Where files are opened from, shared so a read on a thread of its
    /// own can take it there.
    fn files(&self) -> Arc<dyn FileSource>;
    /// What a save writes through.
    fn save_fs(&self) -> &dyn SaveFs;
    /// After a save has succeeded through [`Disk::save_fs`]: makes it
    /// lasting, then calls `done`, at once or later. On the desktop the
    /// save is on disk already. When it fails, nothing of the save is kept
    /// and the reason is passed on.
    fn persist(&self, done: Persisted) {
        done(Ok(()));
    }
    /// After a save that failed through [`Disk::save_fs`]: drops whatever
    /// it left that is not lasting yet. Returns whether every file is then
    /// as it was before the save, whatever the save reported; on the
    /// desktop, where the save wrote to the disk itself, it is as the save
    /// reported.
    fn give_up(&self) -> bool {
        false
    }
}

/// The real disk: [`StdFs`] and [`StdSaveFs`].
#[derive(Clone, Copy, Debug, Default)]
pub struct StdDisk;

impl Disk for StdDisk {
    fn files(&self) -> Arc<dyn FileSource> {
        Arc::new(StdFs)
    }

    fn save_fs(&self) -> &dyn SaveFs {
        &StdSaveFs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disk_persists_at_once() {
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = done.clone();
        StdDisk.persist(Box::new(move |result| {
            assert_eq!(result, Ok(()));
            seen.set(true);
        }));
        assert!(done.get());
        assert!(!StdDisk.give_up(), "the save's own report stands");
    }
}
