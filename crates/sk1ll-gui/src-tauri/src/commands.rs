//! Commands use the Daemon's response types and never retry writes.
//! Draft entries also include byte fingerprints for confirmation review.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sk1ll_daemon::Joined;
use sk1ll_daemon::client::*;
use std::path::{Path, PathBuf};
use tauri::State;

#[derive(Debug, Serialize, Deserialize)]
pub struct CommandError {
    pub message: String,
    pub status: Option<u16>,
    pub unreachable: bool,
}

impl From<ClientError> for CommandError {
    fn from(error: ClientError) -> Self {
        Self { unreachable: error.is_unreachable(), status: error.status, message: error.message }
    }
}

type Result<T> = std::result::Result<T, CommandError>;

pub struct Bridge {
    client: Client,
}

impl Bridge {
    pub fn new(client: Client) -> Self {
        Self { client }
    }
}

// Tauri commands and the bridge use the same daemon response types.
macro_rules! command {
    ($name:ident ($($arg:ident: $ty:ty),*) -> $out:ty, $client:ident ($($value:expr),*)) => {
        impl Bridge {
            pub async fn $name(&self, $($arg: $ty),*) -> Result<$out> {
                let result = self.client.$client($($value),*).await.map_err(Into::into);
                if std::env::var_os("SK1LL_GUI_TRACE").is_some() {
                    eprintln!("sk1ll-gui: command {} {}", stringify!($name), if result.is_ok() { "ok" } else { "failed" });
                }
                result
            }
        }
        #[tauri::command]
        pub async fn $name(bridge: State<'_, Bridge>, $($arg: $ty),*) -> Result<$out> {
            bridge.$name($($arg),*).await
        }
    };
}

command!(init() -> (), init());
command!(status() -> StatusView, status());
command!(fleet() -> FleetView, fleet());
command!(items() -> Vec<ItemView>, items());
command!(skills() -> Vec<ContentEntry>, skills());
command!(skill_tree(query: ContentQuery) -> Vec<FileEntry>, skill_tree(&query));
command!(skill_file(query: FileQuery) -> FileContent, skill_file(&query));
command!(write_skill_file(request: WriteFileRequest) -> (), write_skill_file(&request));
command!(adopt_unmanaged(target: ConflictTarget) -> (), adopt_unmanaged(&target));
command!(fork(name: String) -> (), fork(&name));
command!(diff(item: String) -> DiffView, diff(&item));
command!(commit_message(items: Vec<String>) -> CommitMessage, commit_message(&items));
command!(commit(request: CommitRequest) -> CommitResponse, commit(&request));
command!(restore(request: RestoreRequest) -> RestoreResponse, restore(&request));
command!(pull() -> PullResult, pull());
command!(pull_keep(request: PullKeepRequest) -> PullKeepResult, pull_keep(&request));
command!(conflicts() -> Vec<ConflictView>, conflicts());
command!(recovered() -> Vec<ConflictView>, recovered());
command!(adopt(target: ConflictTarget) -> (), adopt(&target));
command!(overwrite(target: ConflictTarget) -> (), overwrite(&target));
command!(adopt_displaced(id: String) -> PathBuf, adopt_displaced(&id));
command!(discard_displaced(id: String) -> (), discard_displaced(&id));
command!(dismiss_keep_notes() -> usize, dismiss_keep_notes());
command!(harnesses() -> Vec<HarnessView>, harnesses());
command!(setup_harnesses() -> Vec<HarnessChoice>, setup_harnesses());
command!(set_setup_harness(name: String, enabled: bool) -> Vec<HarnessChoice>, set_setup_harness(&name, enabled));
command!(suggest_instance(request: InstanceRequest) -> InstanceSuggestion, suggest_instance(&request));
command!(render_instructions(name: String) -> Vec<InstructionPreview>, render_instructions(&name));
command!(preview_sync() -> SyncResult, preview_sync());
command!(sync_now(fingerprint: String) -> SyncResult, apply_sync_preview(fingerprint));
command!(notifications_enabled() -> bool, notifications_enabled());
command!(set_notifications(enabled: bool) -> bool, set_notifications(enabled));
command!(harness_settings() -> HarnessSettings, harness_settings());
command!(preview_harness(request: HarnessChangeRequest) -> HarnessPreview, preview_harness(&request));
command!(
    set_harness_assignment(harness: String, enabled: bool) -> AssignmentUpdate,
    set_harness_assignment(&harness, enabled)
);
command!(apply_harness(request: HarnessChangeRequest) -> HarnessApplied, apply_harness(&request));
command!(take_out_harness(request: HarnessChangeRequest) -> HarnessTakenOut, take_out_harness(&request));
command!(resolve_import(request: ResolveImportRequest) -> ResolvedSource, resolve_import(&request));
command!(add_import(request: AddImportRequest) -> ImportUpdated, add_import(&request));
command!(imports() -> ImportsView, imports());
command!(
    update_import(name: String, expected: Option<String>) -> ImportUpdated,
    update_reviewed_import(&name, false, expected.as_deref())
);
command!(
    force_update_import(name: String, expected: Option<String>) -> ImportUpdated,
    update_reviewed_import(&name, true, expected.as_deref())
);
command!(import_changes(name: String, upstream: String) -> ImportChanges, import_changes(&name, Some(&upstream)));
command!(
    preview_assignment_copy(machine: String, copy: MachineAssignmentCopy) -> AssignmentCopyPreview,
    preview_assignment_copy(&machine, &copy)
);
command!(
    copy_machine_assignment(machine: String, copy: MachineAssignmentCopy) -> AssignmentUpdate,
    copy_machine_assignment(&machine, &copy)
);
command!(assignment(machine: String) -> AssignmentSnapshot, assignment(&machine));
command!(
    set_assignment(machine: String, changes: AssignmentChanges) -> AssignmentUpdate,
    set_assignment(&machine, &changes)
);
command!(log(query: LogQuery) -> Vec<LogEntry>, log(&query));
command!(orphans() -> OrphansView, orphans());
command!(prune_orphans() -> OrphansPruned, prune_orphans(&PruneOrphans::default()));
command!(log_facets() -> LogFacets, log_facets());
command!(undo(entry: i64) -> AssignmentUpdate, undo(entry));
command!(join(request: JoinApiRequest) -> Joined, join(&request));
command!(join_code(scope: Scope) -> JoinCode, join_code(scope));
command!(remove_machine(machine: String) -> (), remove_machine(&machine));

#[derive(Debug, Serialize, Deserialize)]
pub struct ReviewDraftEntry {
    #[serde(flatten)]
    pub entry: DraftEntry,
    pub fingerprint: String,
}

/// Textual diffs do not distinguish successive edits to binary files or symlinks.
fn draft_fingerprint(repo: &Path, paths: &[PathBuf]) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut paths = paths.to_vec();
    paths.sort();
    for relative in paths {
        let path = repo.join(&relative);
        let bytes = relative.as_os_str().as_encoded_bytes();
        hash.update(bytes.len().to_le_bytes());
        hash.update(bytes);
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() => {
                hash.update(b"symlink");
                let target = std::fs::read_link(&path)?;
                let bytes = target.as_os_str().as_encoded_bytes();
                hash.update(bytes.len().to_le_bytes());
                hash.update(bytes);
            }
            Ok(_) => {
                hash.update(b"file");
                let bytes = std::fs::read(&path)?;
                hash.update(bytes.len().to_le_bytes());
                hash.update(bytes);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => hash.update(b"missing"),
            Err(error) => return Err(error),
        }
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl Bridge {
    pub async fn draft(&self) -> Result<Vec<ReviewDraftEntry>> {
        let repo = self.client.status().await?.repo;
        let entries = self.client.draft().await?;
        tokio::task::spawn_blocking(move || {
            entries
                .into_iter()
                .map(|entry| {
                    let fingerprint = draft_fingerprint(&repo, &entry.paths).map_err(|error| CommandError {
                        message: format!("cannot review {}: {error}", entry.item),
                        status: None,
                        unreachable: false,
                    })?;
                    Ok(ReviewDraftEntry { entry, fingerprint })
                })
                .collect()
        })
        .await
        .map_err(|error| CommandError {
            message: format!("cannot review Draft: {error}"),
            status: None,
            unreachable: false,
        })?
    }
}

impl Bridge {
    /// The config directories this app's environment points at: the Daemon
    /// usually runs without it, so this process sends the variables and the
    /// Daemon derives the candidates.
    pub async fn harness_candidates(&self) -> Result<Vec<HarnessCandidate>> {
        Ok(self.client.harness_candidates(&HarnessCandidatesRequest::from_env()).await?)
    }

    /// First-run setup: the Daemon adds the candidates of this app's
    /// environment that the user `kept`, each as it was reviewed.
    pub async fn adopt_harness_candidates(&self, kept: Vec<ReviewedCandidate>) -> Result<Vec<AdoptedCandidate>> {
        let vars = HarnessCandidatesRequest::from_env().vars;
        Ok(self
            .client
            .adopt_candidates(&AdoptCandidatesRequest { vars, adopt: CandidateSelection::Kept(kept) })
            .await?)
    }
}

/// Not only a Daemon call: the variables come from this process's environment.
#[tauri::command]
pub async fn harness_candidates(bridge: State<'_, Bridge>) -> Result<Vec<HarnessCandidate>> {
    bridge.harness_candidates().await
}

/// Not only a Daemon call: the variables come from this process's environment.
#[tauri::command]
pub async fn adopt_harness_candidates(
    bridge: State<'_, Bridge>,
    kept: Vec<ReviewedCandidate>,
) -> Result<Vec<AdoptedCandidate>> {
    bridge.adopt_harness_candidates(kept).await
}

#[tauri::command]
pub async fn draft(bridge: State<'_, Bridge>) -> Result<Vec<ReviewDraftEntry>> {
    bridge.draft().await
}

/// Local connection metadata only; it contains no credential.
#[tauri::command]
pub fn connection_info(bridge: State<'_, Bridge>) -> String {
    bridge.client.socket().display().to_string()
}

/// Not a Daemon call: whether and how this app can start the Daemon.
#[tauri::command]
pub async fn daemon_service() -> Result<crate::service::ServiceInfo> {
    tauri::async_runtime::spawn_blocking(crate::service::info).await.map_err(|e| local_error(e.to_string()))
}

/// Not a Daemon call: starts it as a user service or a background process.
#[tauri::command]
pub async fn start_daemon() -> Result<sk1ll_daemon::service::Started> {
    tauri::async_runtime::spawn_blocking(crate::service::start)
        .await
        .map_err(|e| local_error(e.to_string()))?
        .map_err(local_error)
}

/// Not a Daemon call: whether this build can update itself (see [`crate::updates`]).
#[tauri::command]
pub fn updater_available<R: tauri::Runtime>(app: tauri::AppHandle<R>) -> bool {
    crate::updates::available(&app)
}

/// Not a Daemon call: asks the releases for a newer app.
#[tauri::command]
pub async fn check_update<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
) -> Result<Option<crate::updates::AvailableUpdate>> {
    crate::updates::check(&app).await.map_err(local_error)
}

/// Not a Daemon call: installs `version`, the update the last check found, restarts the
/// Daemon and relaunches. Progress arrives as [`crate::updates::PROGRESS_EVENT`].
#[tauri::command]
pub async fn install_update<R: tauri::Runtime>(app: tauri::AppHandle<R>, version: String) -> Result<()> {
    crate::updates::install(&app, &version).await.map_err(local_error)
}

/// Restarts the local user service after a local API mismatch.
#[tauri::command]
pub async fn restart_daemon() -> Result<()> {
    tauri::async_runtime::spawn_blocking(crate::service::restart)
        .await
        .map_err(|e| local_error(e.to_string()))?
        .map_err(local_error)
}

/// Not a Daemon call: asks for a folder with the system's folder chooser,
/// starting in `start` (absolute or `~/`) where it exists. The folder is
/// spelled `~/…` when it is in the home directory, as `machine.toml` writes
/// it; `None` if the chooser was closed. The webview gets no dialog or
/// filesystem permission: only this command opens the chooser.
#[tauri::command]
pub async fn pick_folder<R: tauri::Runtime>(app: tauri::AppHandle<R>, start: Option<String>) -> Result<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let start = start.and_then(|s| match (s.strip_prefix("~/"), &home) {
        (Some(rest), Some(home)) => Some(home.join(rest.trim_start_matches('/'))),
        _ if s.starts_with('/') => Some(std::path::PathBuf::from(s)),
        _ => home.clone(),
    });
    let fallback = home.clone();
    let picked = tauri::async_runtime::spawn_blocking(move || {
        let mut dialog = app.dialog().file().set_title("Choose a config folder");
        if let Some(dir) = start.filter(|d| d.is_dir()).or(fallback) {
            dialog = dialog.set_directory(dir);
        }
        dialog.blocking_pick_folder()
    })
    .await
    .map_err(|e| local_error(e.to_string()))?;
    let Some(path) = picked else { return Ok(None) };
    let path = path.into_path().map_err(|e| local_error(e.to_string()))?;
    Ok(Some(home_spelling(&path, home.as_deref())))
}

/// `path` as `~/…` when it is inside `home`, else as it is.
fn home_spelling(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// Opens the fleet deployment guide in the system browser.
#[tauri::command]
pub async fn open_fleet_deployment_docs() -> Result<()> {
    let output = tauri::async_runtime::spawn_blocking(|| {
        std::process::Command::new("xdg-open")
            .arg("https://github.com/0xV1p3r/0xSk1ll/blob/main/docs/fleet.md#deploy-the-server")
            .output()
    })
    .await
    .map_err(|e| local_error(e.to_string()))?
    .map_err(|e| local_error(e.to_string()))?;
    if !output.status.success() {
        return Err(local_error(String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(())
}

fn local_error(message: impl Into<String>) -> CommandError {
    CommandError { message: message.into(), status: None, unreachable: false }
}

impl Bridge {
    /// Resolve the editor destination from the same inventory used by Skills.
    pub(crate) async fn editor_target(&self, item: &str) -> Result<crate::editors::Target> {
        let (kind, name) = item.split_once(':').ok_or_else(|| local_error("Expected skill:<name> or rule:<name>"))?;
        if name.is_empty()
            || name.contains(['/', '\0'])
            || (cfg!(windows) && name.contains('\\'))
            || matches!(name, "." | "..")
        {
            return Err(local_error("Invalid item name"));
        }
        if !matches!(kind, "skill" | "rule") {
            return Err(local_error("Adopt this Unmanaged skill before opening it"));
        }
        let entry = self
            .client
            .skills()
            .await?
            .into_iter()
            .find(|entry| entry.item.as_ref().is_some_and(|reference| reference.to_string() == item))
            .ok_or_else(|| local_error("Item is no longer in Skills"))?;
        match entry.kind {
            ContentType::Import => return Err(local_error("Fork this Import before opening it in an editor")),
            ContentType::Unmanaged => return Err(local_error("Adopt this Unmanaged skill before opening it")),
            _ => {}
        }
        let path = entry.path.ok_or_else(|| local_error("Item has no repo path"))?;
        let repo = self.client.status().await?.repo;
        crate::editors::validate_target(&repo, &path, entry.kind == ContentType::Rule).map_err(local_error)
    }
}

impl Bridge {
    /// The Daemon's own `machine.toml`, the only configuration file the app
    /// opens; created empty (with a pointer to the docs) if it doesn't exist.
    pub(crate) async fn machine_config_target(&self) -> Result<crate::editors::Target> {
        let path = self.client.machine_config_path().await?;
        tokio::task::spawn_blocking(move || crate::editors::config_target(&path))
            .await
            .map_err(|e| local_error(e.to_string()))?
            .map_err(local_error)
    }
}

fn preference_path<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf> {
    use tauri::Manager;
    Ok(app.path().app_config_dir().map_err(|e| local_error(e.to_string()))?.join("editors.json"))
}

#[tauri::command]
pub fn editors<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    cache: State<'_, crate::editors::EditorCache>,
    refresh: Option<bool>,
) -> Result<crate::editors::EditorsView> {
    let mut guard = cache.0.lock().map_err(|_| local_error("Editor cache unavailable"))?;
    if refresh.unwrap_or(false) || guard.is_none() {
        *guard = Some(crate::editors::Discovery::environment().detect());
    }
    let editors = guard.as_ref().unwrap();
    let preference = std::fs::read(preference_path(&app)?)
        .ok()
        .and_then(|b| serde_json::from_slice::<crate::editors::Preferences>(&b).ok())
        .and_then(|p| p.preferred_editor);
    let preferred_editor =
        preference.filter(|id| editors.iter().any(|e| &e.view.id == id)).unwrap_or_else(|| editors[0].view.id.clone());
    Ok(crate::editors::EditorsView { editors: editors.iter().map(|e| e.view.clone()).collect(), preferred_editor })
}

#[tauri::command]
pub async fn open_in_editor<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    bridge: State<'_, Bridge>,
    cache: State<'_, crate::editors::EditorCache>,
    editor_id: String,
    item: String,
) -> Result<()> {
    let editor = {
        let mut guard = cache.0.lock().map_err(|_| local_error("Editor cache unavailable"))?;
        let editors = guard.get_or_insert_with(|| crate::editors::Discovery::environment().detect());
        editors
            .iter()
            .find(|e| e.view.id == editor_id)
            .cloned()
            .ok_or_else(|| local_error("Editor is not available; refresh the editor list"))?
    };
    let target = bridge.editor_target(&item).await?;
    let path = preference_path(&app)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| local_error(e.to_string()))?;
    crate::editors::launch(&editor, &target).map_err(local_error)?;
    let bytes = serde_json::to_vec(&crate::editors::Preferences { preferred_editor: Some(editor_id) })
        .map_err(|e| local_error(e.to_string()))?;
    std::fs::write(path, bytes)
        .map_err(|e| local_error(format!("Editor opened, but preference could not be saved: {e}")))?;
    Ok(())
}

#[tauri::command]
pub async fn open_machine_config(
    bridge: State<'_, Bridge>,
    cache: State<'_, crate::editors::EditorCache>,
    editor_id: String,
) -> Result<()> {
    let editor = {
        let mut guard = cache.0.lock().map_err(|_| local_error("Editor cache unavailable"))?;
        let editors = guard.get_or_insert_with(|| crate::editors::Discovery::environment().detect());
        editors
            .iter()
            .find(|e| e.view.id == editor_id)
            .cloned()
            .ok_or_else(|| local_error("Editor is not available; refresh the editor list"))?
    };
    let target = bridge.machine_config_target().await?;
    crate::editors::launch(&editor, &target).map_err(local_error)
}

command!(push() -> PushResult, push());
command!(create_item(request: CreateItemRequest) -> (), create_item(&request));
command!(delete_item(request: DeleteItemRequest) -> (), delete_item(&request));
command!(rename_item(request: RenameItemRequest) -> RenameItemResponse, rename_item(&request));
command!(check_imports() -> ImportsView, check_imports());
command!(remove_import(name: String) -> (), remove_import(&name));
command!(conflict_diff(request: ConflictDiffRequest) -> DiffView, conflict_diff(&request));

#[tauri::command]
pub fn set_preferred_editor<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    cache: State<'_, crate::editors::EditorCache>,
    editor_id: String,
) -> Result<()> {
    let mut guard = cache.0.lock().map_err(|_| local_error("Editor cache unavailable"))?;
    let editors = guard.get_or_insert_with(|| crate::editors::Discovery::environment().detect());
    if !editors.iter().any(|e| e.view.id == editor_id) {
        return Err(local_error("Editor is not available; refresh the editor list"));
    }
    let path = preference_path(&app)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| local_error(e.to_string()))?;
    let bytes = serde_json::to_vec(&crate::editors::Preferences { preferred_editor: Some(editor_id) })
        .map_err(|e| local_error(e.to_string()))?;
    std::fs::write(path, bytes).map_err(|e| local_error(e.to_string()))
}
