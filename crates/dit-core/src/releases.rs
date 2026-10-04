//! Release plans (DESIGN.md §15.2): reading them from the index and the one
//! write that changes them.

use dit_index::IndexedRelease;
use dit_model::{validate_release_version, ReleasePatch};

use crate::{Dit, DitError, Transaction};

impl Dit {
    /// Every release plan (DESIGN.md §15.2), dated ones first by target date,
    /// then the undated by version — the roadmap's lane order. Answers from
    /// the index like every read.
    pub fn releases(&self) -> Result<Vec<IndexedRelease>, DitError> {
        Ok(self.index.releases()?)
    }

    /// One release plan by version. A version that could not be a folder
    /// name is simply not there — never an error, never a path.
    pub fn release(&self, version: &str) -> Result<Option<IndexedRelease>, DitError> {
        if validate_release_version(version).is_err() {
            return Ok(None);
        }
        Ok(self.index.release(version)?)
    }
}

impl<'a> Transaction<'a> {
    /// Patch a release plan's status or target date (DESIGN.md §15.2) —
    /// surgical, like an issue patch. The plan must already exist:
    /// creating one is `dit release plan`'s job (v0.9).
    pub fn set_release(&mut self, version: &str, patch: ReleasePatch) -> Result<(), DitError> {
        match self.store_tx.set_release(version, &patch) {
            Ok(()) => Ok(()),
            Err(dit_store::StoreError::NotFound(name)) => {
                Err(DitError::Missing(format!("release plan `{name}`")))
            }
            Err(e) => Err(e.into()),
        }
    }
}
