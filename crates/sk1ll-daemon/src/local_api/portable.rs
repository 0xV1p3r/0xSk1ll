//! A Machine's configuration as a file to take elsewhere (`/config`). The
//! client reads and writes the file; the engine only sees its text.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub use sk1ll_core::portable::{
    AppPreferences, AssignmentRestore, HarnessAssignmentRestore, HarnessEffect, HarnessRestore, MissingItem,
    Parts as RestoreParts, PathMapping, PathReview, Switched, Theme,
};

use super::{LibraryRestore, PlacementView};

/// `POST /config/export`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportConfigRequest {
    /// The app's own preferences, which only the app knows.
    #[serde(default)]
    pub app: Option<AppPreferences>,
}

/// The file's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedConfig {
    pub text: String,
    /// What in it may not fit another Machine.
    pub warnings: Vec<String>,
}

/// `POST /config/preview` and `POST /config/restore`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreConfigRequest {
    #[serde(flatten)]
    pub request: sk1ll_core::portable::Request,
    /// The preview's, for `POST /config/restore`: 409 if what it was made
    /// from changed since.
    #[serde(default)]
    pub fingerprint: Option<String>,
}

/// What restoring a file would do here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreConfigPreview {
    pub fingerprint: String,
    /// `machine.toml`.
    pub path: PathBuf,
    /// The parts the file has at all.
    pub contents: RestoreParts,
    pub harnesses: Vec<HarnessRestore>,
    /// Harnesses of this Machine the file doesn't have: left as they are.
    pub kept: Vec<String>,
    /// Presets that were on where the file comes from, because their
    /// directory was there, and aren't here.
    pub not_detected: Vec<String>,
    pub paths: Vec<PathReview>,
    /// `None`: the file has none, or that part isn't restored.
    pub assignment: Option<AssignmentRestore>,
    /// `None`: it stays as it is.
    pub notifications: Option<Switched>,
    /// What is added to the Library's marks. `None`: the file has none, or
    /// that part isn't restored.
    pub library: Option<LibraryRestore>,
    /// The app's preferences in the file, for the app to apply.
    pub app: Option<AppPreferences>,
    /// What sk1ll placed where a Harness stops being synced, which stays.
    pub placed: Vec<PlacementView>,
    /// What the sync after it does.
    pub sync: Vec<PlacementView>,
    /// Why it can't be restored as asked; each Harness has its own besides.
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
    /// An earlier restore stopped half-way: restoring again finishes it, even
    /// where nothing else changes.
    pub unfinished: bool,
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoredConfig {
    /// `false`: it stopped half-way. The Assignment is restored, and
    /// `machine.toml` is not.
    pub complete: bool,
    /// The Harnesses that are off because it stopped.
    pub paused: Vec<String>,
    /// `machine.toml` as it was before, unless it didn't change.
    pub previous: Option<PathBuf>,
    /// Why it stopped, or what the sync after it failed to place.
    pub errors: Vec<String>,
}
