#![cfg(unix)]

pub mod closing;
pub mod commands;
pub mod editors;
pub mod events;
pub mod service;
pub mod updates;
pub mod window;

use sk1ll_daemon::client::Client;
use tauri::{Emitter, Manager, RunEvent};

pub fn run() {
    window::pass_on_activation_token();
    let client = Client::default_socket().expect("cannot determine the Daemon socket");
    eprintln!("sk1ll-gui: Daemon socket {}", client.socket().display());
    let context = tauri::generate_context!();
    let instance = window::instance_id(&context.config().identifier, client.socket());
    let builder = tauri::Builder::default()
        // First, so a second launch leaves before it does anything else. The restart into an
        // update releases the name before it starts the new app.
        .plugin(
            tauri_plugin_single_instance::Builder::new()
                .dbus_id(instance)
                .callback(|app, args, _cwd| window::focus(app, &args))
                .build(),
        )
        // Used only by the `pick_folder` command; the webview has no dialog permission.
        .plugin(tauri_plugin_dialog::init())
        .manage(editors::EditorCache::default())
        .manage(commands::Bridge::new(client.clone()))
        .manage(updates::Found::default())
        .manage(closing::Closing::default())
        .setup(move |app| {
            updates::register(app.handle())?;
            let handle = app.handle().clone();
            let task = tauri::async_runtime::spawn(events::forward(client.clone(), move |name, payload| {
                let _ = handle.emit(name, payload);
            }));
            app.manage(EventTask(task));
            closing::guard(&window::open(app.handle())?);
            Ok(())
        });
    register_commands(builder).build(context).expect("failed to run sk1ll-gui").run(|app, event| {
        if let RunEvent::Exit = event {
            window::remember(app);
        }
    });
}

/// Registers the desktop app's IPC commands on the given Tauri runtime.
pub fn register_commands<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        commands::push,
        commands::create_item,
        commands::delete_item,
        commands::rename_item,
        commands::check_imports,
        commands::remove_import,
        commands::conflict_diff,
        commands::set_preferred_editor,
        commands::skills,
        commands::skill_tree,
        commands::skill_file,
        commands::search_skills,
        commands::lint,
        commands::explain,
        commands::edit_tags,
        commands::edit_tags_of_many,
        commands::collections,
        commands::create_collection,
        commands::edit_collection,
        commands::delete_collection,
        commands::relations,
        commands::item_relations,
        commands::edit_relations,
        commands::impact,
        commands::related_imports,
        commands::write_skill_file,
        commands::adopt_unmanaged,
        commands::fork,
        commands::init,
        commands::clone_repo,
        commands::change_backup,
        commands::check_backup,
        commands::divergence,
        commands::resolve_divergence,
        commands::confirm_harnesses,
        commands::peers,
        commands::probe_peer,
        commands::trust_host,
        commands::set_up_key,
        commands::add_peer,
        commands::set_peer_destinations,
        commands::tailnet,
        commands::answer_peer,
        commands::remove_peer,
        commands::let_peer_manage,
        commands::set_peer_assignment,
        commands::status,
        commands::items,
        commands::draft,
        commands::diff,
        commands::commit_message,
        commands::commit,
        commands::restore,
        commands::pull,
        commands::pull_keep,
        commands::conflicts,
        commands::recovered,
        commands::adopt,
        commands::overwrite,
        commands::adopt_displaced,
        commands::discard_displaced,
        commands::discard_recovered,
        commands::dismiss_keep_notes,
        commands::harnesses,
        commands::setup_harnesses,
        commands::set_setup_harness,
        commands::adopt_harness_candidates,
        commands::suggest_instance,
        commands::harness_candidates,
        commands::pick_folder,
        commands::notifications_enabled,
        commands::set_notifications,
        commands::harness_settings,
        commands::render_instructions,
        commands::preview_sync,
        commands::sync_now,
        commands::preview_harness,
        commands::apply_harness,
        commands::take_out_harness,
        commands::set_harness_assignment,
        commands::open_machine_config,
        commands::daemon_service,
        commands::start_daemon,
        commands::restart_daemon,
        commands::updater_available,
        commands::check_update,
        commands::install_update,
        commands::open_machines_docs,
        commands::open_url,
        commands::close_state,
        commands::imports,
        commands::resolve_import,
        commands::add_import,
        commands::update_import,
        commands::force_update_import,
        commands::import_changes,
        commands::assignment,
        commands::set_assignment,
        commands::item_history,
        commands::deleted_items,
        commands::compare_revisions,
        commands::preview_restore_revision,
        commands::restore_revision,
        commands::activity,
        commands::library,
        commands::edit_library,
        commands::save_search,
        commands::delete_search,
        commands::assignment_history,
        commands::assignment_change,
        commands::compare_assignments,
        commands::named_assignments,
        commands::save_named_assignment,
        commands::rename_named_assignment,
        commands::delete_named_assignment,
        commands::preview_assignment_restore,
        commands::restore_assignment,
        commands::export_config,
        commands::preview_restore_config,
        commands::restore_config,
        commands::save_config_file,
        commands::open_config_file,
        commands::recovery,
        commands::preview_recovery_restore,
        commands::restore_recovered,
        commands::preview_recovery_discard,
        commands::discard_reviewed,
        commands::export_recovered,
        commands::connection_info,
        commands::editors,
        commands::open_in_editor,
    ])
}

// Abort the one subscription task when the app is dropped.
struct EventTask(tauri::async_runtime::JoinHandle<()>);

impl Drop for EventTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}
