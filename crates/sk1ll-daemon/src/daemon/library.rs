//! This Machine's marks on the Library (ADR 0020), and when its items last
//! changed.

use super::*;

use sk1ll_core::library::{EditLibrary, Library};

use crate::local_api::{LibraryMarks, LibraryView, SaveSearch};
use crate::store::library::Marks;

impl Daemon {
    /// A reader: no engine mutex. What can't be read leaves the rest.
    pub(crate) fn library(&self) -> LibraryView {
        let changes = Repo::open_git_only(self.repo_root()).and_then(|repo| sk1ll_core::history::last_changes(&repo));
        let (changed, changed_problem) = match changes {
            Ok(changed) => (changed, None),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let sync_error = lock(&self.sync_error).clone();
        LibraryView { marks: self.library_marks(), changed, changed_problem, sync_error }
    }

    fn library_marks(&self) -> LibraryMarks {
        let Marks { library: Library { favorites, pins, searches }, problem } = self.library.read();
        LibraryMarks { favorites: favorites.into_iter().collect(), pins, searches, problem }
    }

    pub(crate) fn edit_library(&self, edit: &EditLibrary) -> Result<LibraryMarks> {
        self.change_library(|library| Ok(library.edited(edit)?))
    }

    pub(crate) fn save_search(&self, req: SaveSearch) -> Result<LibraryMarks> {
        self.change_library(|library| {
            let mut next = library.clone();
            next.save_search(req.search, req.replace)?;
            Ok(next)
        })
    }

    pub(crate) fn delete_search(&self, name: &str) -> Result<LibraryMarks> {
        self.change_library(|library| {
            let mut next = library.clone();
            match next.delete_search(name) {
                true => Ok(next),
                false => Err(Error::NotFound(format!("there is no saved search named `{name}`"))),
            }
        })
    }

    /// A write, but not an engine operation: it touches nothing else, so it
    /// waits for no sync.
    pub(super) fn change_library(&self, change: impl FnOnce(&Library) -> Result<Library>) -> Result<LibraryMarks> {
        self.require_writer()?;
        if self.library.change(change)? {
            self.event(Event::Library);
        }
        Ok(self.library_marks())
    }
}
