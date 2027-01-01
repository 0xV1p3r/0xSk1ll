#![cfg(unix)]
#![recursion_limit = "256"]

use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
    response::Response,
};
use serde_json::{Value, json};
use sk1ll_daemon::client::Client;
use sk1ll_gui::{
    closing::{EditState, Guard, Question, Step},
    commands::Bridge,
    editors::EditorCache,
    events, register_commands,
    window::{Placement, Size, Tracker, instance_id},
};
use sk1ll_testkit::{Home, child, outcome, read, write};
use tauri::{
    WebviewWindow, WebviewWindowBuilder,
    ipc::{CallbackFn, InvokeBody},
    test::{self, MockRuntime},
    webview::InvokeRequest,
};
use tokio::{net::UnixListener, time::timeout};

struct Desktop {
    _app: tauri::App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
}

impl Desktop {
    fn new(socket: &Path, data: &Path) -> Self {
        let app = register_commands(test::mock_builder())
            .manage(Bridge::new(Client::new(socket)))
            .manage(EditorCache::default())
            .build(test::mock_context(test::noop_assets()))
            .unwrap();
        let window = WebviewWindowBuilder::new(&app, "main", Default::default())
            .data_directory(data.to_path_buf())
            .build()
            .unwrap();
        Self { _app: app, window }
    }

    fn call(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        test::get_ipc_response(
            &self.window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: test::INVOKE_KEY.into(),
            },
        )
        .map(|response| response.deserialize().unwrap())
    }

    #[track_caller]
    fn invoke(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args).unwrap_or_else(|error| panic!("{cmd}: {error}"))
    }
}

type Requests = Arc<Mutex<Vec<(String, Value)>>>;
type Replies = BTreeMap<String, (StatusCode, Value)>;

struct DaemonStub {
    task: tokio::task::JoinHandle<()>,
    socket: PathBuf,
    requests: Requests,
}

impl DaemonStub {
    fn start(directory: &Path, replies: Replies) -> Self {
        let requests = Requests::default();
        let router = Router::new().fallback(respond).with_state((requests.clone(), replies));
        let (socket, task) = serve(directory, router);
        Self { task, socket, requests }
    }
}

impl Drop for DaemonStub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Replies 200 with each body.
fn ok<const N: usize>(rows: [(&str, Value); N]) -> Replies {
    rows.into_iter().map(|(route, body)| (route.to_owned(), (StatusCode::OK, body))).collect()
}

fn serve(directory: &Path, router: Router) -> (PathBuf, tokio::task::JoinHandle<()>) {
    let socket = directory.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (socket, task)
}

async fn respond(State((requests, replies)): State<(Requests, Replies)>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let route = format!("{} {}", parts.method, parts.uri);
    let bytes = to_bytes(body, 4096).await.unwrap();
    let body = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() };
    requests.lock().unwrap().push((route.clone(), body));
    let (status, value) = replies.get(&route).cloned().unwrap_or((StatusCode::NOT_FOUND, Value::Null));
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(if status == StatusCode::NO_CONTENT || value.is_null() {
            Body::empty()
        } else {
            Body::from(value.to_string())
        })
        .unwrap()
}

fn status(repo: &Path) -> Value {
    json!({
        "machine_id":"alpha", "backup":null, "repo_ready":true, "repo":repo, "headline":"drafting", "last_error":null,
        "assignment_revision":1, "report":{}, "draft_commit_complete":false,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_commands_preserve_daemon_payloads_and_return_errors_without_retrying() {
    let directory = tempfile::tempdir().unwrap();
    let query = json!({"item":"unmanaged:pdf", "hash":"sha256:one", "harness":"claude"});
    let file_query = json!({"item":"unmanaged:pdf", "hash":"sha256:one", "harness":"claude", "path":"docs/a b.md"});
    let file = json!({"path":"docs/a b.md", "text":"# PDF", "binary":false, "too_large":false, "size":5, "fingerprint":"sha256:loaded"});
    let change = json!({"change":{"op":"disable","name":"codex"}});
    let changes = json!({"changes":[{"harness":"claude","kind":"skill","item_id":"local-id","name":"local","enabled":true}],
        "expected":{"revision":7}});
    let reviewed = json!([{"item":"skill:pdf","fingerprint":"sha256:reviewed"}]);
    let commit = json!({"items":["skill:pdf"],"message":"Ship PDF","author":null,"reviewed":reviewed});
    let restore = json!({"items":["skill:pdf"],"all":false,"reviewed":reviewed});
    let resolve = json!({"link":"https://github.com/example/skills/tree/main/skills/pdf","path":""});
    let import =
        json!({"name":"pdf","source":"github:example/skills","path":"skills/pdf","ref":"main","commit":"abcdef"});
    let backup = json!({"do":"set","url":"git@example.com:skills.git"});
    let settled = json!({"ours":"abc","theirs":"def","settled":{"a.md":{"take":"theirs"}}});
    let peer = json!({"destination":"dev@b","machine":"m-b"});
    let peers = json!({"machine":{"id":"m-a","name":"alpha"},"peers":[],"requests":[]});
    let write_file = json!({"item":"rule:style","harness":null,"hash":null,"path":"style.md",
        "content":"# Updated","expected":"sha256:loaded"});
    let create = json!({"kind":"skill","name":"pdf","description":"PDF"});
    let delete = json!({"kind":"rule","name":"style"});
    let rename = json!({"kind":"skill","name":"pdf","to":"docs"});
    let target = json!({"harness":"claude","name":"pdf","kind":"skill"});
    let collection = json!({"id":"c1","name":"Docs","description":null,"items":[{"id":"one","item":"skill:pdf"}]});
    let create_collection = json!({"name":"Docs","description":null,"items":["skill:pdf"]});
    let edit_collection =
        json!({"id":"c1","name":"Writing","description":null,"add":[],"remove":["skill:pdf"],"remove_ids":["gone"]});

    // Each row: registered Tauri name, IPC arguments, the one daemon request it makes, the
    // request body, and the daemon's reply. `connection_info` answers without a request.
    let cases = json!([
        ["connection_info", {}, "", null, 200, directory.path().join("daemon.sock")],
        ["clone_repo", {"url":"git@example.com:skills.git"}, "POST /clone", {"url":"git@example.com:skills.git"}, 204, null],
        ["change_backup", {"change":backup}, "POST /backup", backup, 200,
            {"url":"git@example.com:skills.git","automatic":true,"state":"pending"}],
        ["check_backup", {}, "POST /backup/check", null, 409, {"error":"No backup"}],
        ["divergence", {"source":"m-b"}, "GET /divergence?source=m-b", null, 409, {"error":"Nothing diverged"}],
        ["resolve_divergence", {"request":settled}, "POST /divergence/resolve", settled, 200, {"state":"updated","from":"abc","to":"fed"}],
        ["confirm_harnesses", {}, "POST /harnesses/confirm", null, 204, null],
        ["peers", {}, "GET /peers", null, 200, peers],
        ["probe_peer", {"destination":"dev@b","machine":"m-b"}, "POST /peers/probe", {"destination":"dev@b","machine":"m-b"}, 200,
            {"found":{"machine":{"id":"m-b","name":"b"},"version":"0.5.0","brings_repo":false,"takes_repo":true,"linked":false},"offers_key":true}],
        ["trust_host", {"request":{"destination":"dev@b","fingerprint":"SHA256:x","machine":"m-b"}}, "POST /peers/trust",
            {"destination":"dev@b","fingerprint":"SHA256:x","machine":"m-b"}, 200, {"problem":{"step":"login","message":"no","lasting":true},"offers_key":false}],
        ["set_up_key", {"request":{"destination":"dev@b","answers":[{"question":"Password: ","answer":"x"}]}}, "POST /peers/key",
            {"destination":"dev@b","answers":[{"question":"Password: ","answer":"x"}]}, 200, {"asked":["Password: "],"line":"ssh-ed25519"}],
        ["add_peer", {"request":peer}, "POST /peers", peer, 200, peers],
        ["set_peer_destinations", {"id":"m-b","destinations":["dev@b.lan","dev@b"]}, "PUT /peers/m-b/destinations",
            {"destinations":["dev@b.lan","dev@b"]}, 200, peers],
        ["tailnet", {}, "GET /tailnet", null, 200, {"state":"up","machines":[]}],
        ["answer_peer", {"id":"m-b","request":"r1","accept":true}, "POST /peers/m-b/answer", {"request":"r1","accept":true}, 200,
            peers],
        ["let_peer_manage", {"id":"m-b","allow":true}, "POST /peers/m-b/manage", {"allow":true}, 200, peers],
        ["remove_peer", {"id":"a/b"}, "DELETE /peers/a%2Fb", null, 200, peers],
        ["set_peer_assignment", {"id":"m-b","changes":changes}, "PUT /peers/m-b/assignment", changes, 409,
            {"error":"the Assignment changed since revision 7"}],
        ["items", {}, "GET /items", null, 200,
            [{"item":"skill:pdf","in_baseline":true,"draft":null,"unpushed":false,"description":"Read PDF files","id":null}]],
        ["assignment", {}, "GET /assignment", null, 200, {"revision":7,"harnesses":{}}],
        ["draft", {}, "GET /draft", null, 200,
            [{"item":"skill:pdf","change":"added","paths":["personal/pdf/SKILL.md"],"fingerprint":"sha256:reviewed"}]],
        ["diff", {"item":"skill:pdf"}, "GET /draft/diff?item=skill%3Apdf", null, 200, {"item":"skill:pdf","diff":"+new\n"}],
        ["commit_message", {"items":["skill:pdf","rule:git"]}, "GET /commit/message?items=skill%3Apdf%2Crule%3Agit", null, 200,
            {"items":["skill:pdf","rule:git"],"message":"prefilled"}],
        ["commit", {"request":commit}, "POST /commit", commit, 200,
            {"sha":"abc","items":["skill:pdf"],"message":"Ship PDF"}],
        ["pull", {}, "POST /pull", null, 200, {"state":"blocked","baseline":"abc","items":["skill:pdf"]}],
        ["restore", {"request":restore}, "POST /restore", restore, 200,
            {"discarded":["skill:pdf"]}],
        ["set_assignment", {"changes":changes}, "PUT /assignment", changes, 409,
            {"error":"the Assignment changed since revision 7"}],
        ["adopt", {"target":target}, "POST /conflicts/adopt", target, 204, null],
        ["overwrite", {"target":target}, "POST /conflicts/overwrite", target, 204, null],
        ["adopt_displaced", {"id":"a/b"}, "POST /conflicts/displaced/a%2Fb/adopt", null, 200, "/tmp/skills/personal/pdf"],
        ["discard_displaced", {"id":"a/b"}, "POST /conflicts/displaced/a%2Fb/discard", null, 204, null],
        ["discard_recovered", {"request":{"ids":["a","b"]}}, "POST /conflicts/displaced/discard", {"ids":["a","b"]}, 200,
            {"left":[{"id":"b","error":"belongs to another repo"}]}],
        ["resolve_import", {"request":resolve}, "POST /imports/resolve", resolve, 200,
            {"source":"github:example/skills","git_ref":"main","commit":"abcdef","candidates":[]}],
        ["add_import", {"request":import}, "POST /imports/add", import, 409, {"error":"Import name already exists"}],
        ["skill_tree", {"query":query}, "GET /skills/tree?item=unmanaged%3Apdf&hash=sha256%3Aone&harness=claude", null, 200,
            [{"path":"SKILL.md","kind":"file","size":12}]],
        ["skill_file", {"query":file_query},
            "GET /skills/file?item=unmanaged%3Apdf&hash=sha256%3Aone&harness=claude&path=docs%2Fa%20b.md", null, 200, file],
        ["write_skill_file", {"request":write_file}, "POST /skills/file", write_file, 409, {"error":"File changed on disk"}],
        ["search_skills", {"query":{"q":"a b"}}, "GET /skills/search?q=a%20b", null, 200, {"items":[],"truncated":false}],
        ["lint", {}, "GET /lint", null, 200, {"findings":[],"checked":0}],
        ["explain", {"query":{"item":"skill:pdf","harness":"claude"}}, "GET /explain?item=skill%3Apdf&harness=claude", null, 200,
            {"item":"skill:pdf","id":"one","harnesses":[]}],
        ["edit_tags", {"request":{"item":"skill:pdf","add":["docs"],"remove":[]}}, "POST /items/tags",
            {"item":"skill:pdf","add":["docs"],"remove":[]}, 200, {"item":"skill:pdf","tags":["docs"]}],
        ["edit_tags_of_many", {"request":{"items":["skill:pdf"],"add":["docs"],"remove":[]}}, "POST /items/tags/bulk",
            {"items":["skill:pdf"],"add":["docs"],"remove":[]}, 200, [{"item":"skill:pdf","tags":["docs"]}]],
        ["collections", {}, "GET /collections", null, 200, {"collections":[collection],"problem":null}],
        ["create_collection", {"request":create_collection}, "POST /collections", create_collection, 200, collection],
        ["edit_collection", {"request":edit_collection}, "POST /collections/edit", edit_collection, 409,
            {"error":"collections.toml changed while it was edited; try again"}],
        ["delete_collection", {"id":"c1"}, "POST /collections/delete", {"id":"c1"}, 204, null],
        ["relations", {}, "GET /relations", null, 200, {"items":[],"cycles":[],"problem":null}],
        ["item_relations", {"item":"skill:pdf"}, "GET /relations/item?item=skill%3Apdf", null, 409, {"error":"a pull is pending"}],
        ["edit_relations", {"request":{"item":"skill:pdf","set":[],"remove":["skill:web"]}}, "POST /relations/edit",
            {"item":"skill:pdf","set":[],"remove":["skill:web"]}, 409, {"error":"a pull is pending"}],
        ["impact", {"change":{"do":"delete_item","item":"skill:pdf"}}, "POST /impact",
            {"do":"delete_item","item":"skill:pdf"}, 200, {"harnesses":[],"required_by":[],"problem":null}],
        ["related_imports", {"request":{"source":"github:o/r","git_ref":"HEAD","commit":"abcdef","paths":["pdf"]}},
            "POST /imports/related", {"source":"github:o/r","git_ref":"HEAD","commit":"abcdef","paths":["pdf"]}, 200,
            {"related":[]}],
        ["adopt_unmanaged", {"target":target}, "POST /skills/adopt", target, 204, null],
        ["fork", {"name":"pdf"}, "POST /imports/fork", {"name":"pdf"}, 409, {"error":"Skill changed"}],
        ["create_item", {"request":create}, "POST /items/create", create, 204, null],
        ["delete_item", {"request":delete}, "POST /items/delete", delete, 204, null],
        ["rename_item", {"request":rename}, "POST /items/rename", rename, 200, {"item":"skill:docs"}],
        ["remove_import", {"request":{"name":"pdf","force":true}}, "POST /imports/remove", {"name":"pdf","force":true}, 204, null],
        ["check_imports", {}, "POST /imports/check", null, 200, {"imports":[],"updates":[],"errors":[],"checked_at":1}],
        ["push", {}, "POST /push", null, 200, {"pushed":true}],
        ["conflict_diff", {"request":{"id":"recovered"}}, "POST /conflicts/diff", {"id":"recovered"}, 200,
            {"item":"skill:pdf","diff":"+draft"}],
        ["preview_harness", {"request":change}, "POST /harnesses/preview", change, 200,
            {"path":"/h/machine.toml","fingerprint":"preview","name":"codex","before":null,"after":null,
             "placed":[{"harness":"codex","kind":"remove","item":"skill","name":"pdf","dest":"/h/pdf","reason":null}],
             "sync":[]}],
        ["render_instructions", {"name":"codex"}, "GET /harnesses/codex/render", null, 200, []],
        ["preview_sync", {}, "GET /sync", null, 200, {"conflicts":[],"actions":[]}],
        ["sync_now", {"fingerprint":"reviewed"}, "POST /sync", {"dry_run":false,"force":false,"fingerprint":"reviewed"}, 200,
            {"conflicts":[]}],
    ]);
    let cases: Vec<(String, Value, String, Value, u16, Value)> = serde_json::from_value(cases).unwrap();

    let replies = cases
        .iter()
        .filter(|case| !case.2.is_empty())
        .map(|case| (case.2.clone(), (StatusCode::from_u16(case.4).unwrap(), case.5.clone())))
        .collect();
    let daemon = DaemonStub::start(directory.path(), replies);
    let desktop = Desktop::new(&daemon.socket, &directory.path().join("webview"));
    for (cmd, args, route, body, status, response) in cases {
        let result = desktop.call(&cmd, args);
        if status == 409 {
            assert_eq!(
                result.unwrap_err(),
                json!({"status":409,"message":response["error"],"unreachable":false}),
                "{cmd}"
            );
        } else {
            // Older daemon responses omit optional fields. Require the supplied fields at IPC.
            let actual = result.unwrap_or_else(|error| panic!("{cmd}: {error}"));
            if let Some(fields) = response.as_object() {
                for (field, value) in fields {
                    assert_eq!(&actual[field], value, "{cmd}.{field}");
                }
            } else {
                assert_eq!(actual, response, "{cmd}");
            }
        }
        let mut requests = daemon.requests.lock().unwrap();
        let expected: Vec<_> = (!route.is_empty()).then_some((route, body)).into_iter().collect();
        assert_eq!(*requests, expected, "{cmd}");
        requests.clear();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn desktop_distinguishes_a_missing_daemon_from_a_missing_route() {
    let directory = tempfile::tempdir().unwrap();
    let socket = directory.path().join("missing.sock");
    let desktop = Desktop::new(&socket, &directory.path().join("offline"));
    let error = desktop.call("status", json!({})).unwrap_err();
    assert_eq!(error["unreachable"], true);
    assert!(error["status"].is_null());
    assert!(error["message"].as_str().unwrap().contains("cannot reach the Daemon"));

    let daemon = DaemonStub::start(directory.path(), Replies::new());
    let desktop = Desktop::new(&daemon.socket, &directory.path().join("connected"));
    let error = desktop.call("harness_settings", json!({})).unwrap_err();
    assert_eq!(error, json!({"message":"404 Not Found","status":404,"unreachable":false}));
}

#[tokio::test]
async fn event_task_reconnects_after_failures_eof_and_malformed_events_and_forwards_valid_ones() {
    use axum::routing::get;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::mpsc;

    async fn events(State(attempts): State<Arc<AtomicUsize>>) -> Response {
        let stream = match attempts.fetch_add(1, Ordering::SeqCst) {
            1 => concat!(
                "event: assignment\ndata: {\"type\":\"assignment\",\"revision\":9}\n\n",
                "event: draft\ndata: {\"type\":\"draft\"}\n\n"
            ),
            2 => "event: draft\ndata: {not json\n\n",
            _ => return Response::builder().status(503).body(Body::empty()).unwrap(),
        };
        Response::builder().header(header::CONTENT_TYPE, "text/event-stream").body(Body::from(stream)).unwrap()
    }
    let attempts = Arc::new(AtomicUsize::new(0));
    let directory = tempfile::tempdir().unwrap();
    let (socket, server) =
        serve(directory.path(), Router::new().route("/events", get(events)).with_state(attempts.clone()));
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let task = tokio::spawn(events::forward(Client::new(socket), move |name, value| {
        sender.send((name.to_string(), value)).unwrap();
    }));
    let mut seen = Vec::new();
    timeout(Duration::from_secs(8), async {
        while seen.len() < 8 {
            seen.push(receiver.recv().await.unwrap());
        }
    })
    .await
    .unwrap();
    task.abort();
    server.abort();
    assert_eq!(seen[0].0, "daemon-connection");
    assert_eq!(seen[0].1["reachable"], false);
    assert_eq!(seen[0].1["retry_in_ms"], 500);
    assert_eq!(seen[1].1["reachable"], true);
    assert_eq!(seen[2], ("assignment".into(), json!({"type":"assignment","revision":9})));
    assert_eq!(seen[3], ("draft".into(), json!({"type":"draft"})));
    assert_eq!(seen[4].1["retry_in_ms"], 500, "a valid event restores backoff");
    assert_eq!(seen[5].1["reachable"], true);
    assert_eq!(seen[6].1["reachable"], false, "a malformed event drops the subscription");
    assert_eq!(seen[6].1["retry_in_ms"], 1000);
    assert_eq!(seen[7].1["retry_in_ms"], 2000);
    assert_eq!(attempts.load(Ordering::SeqCst), 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editors_use_daemon_paths_and_keep_names_in_one_argument() {
    let Some(root) = child::dir() else {
        let home = Home::new();
        let root = home.path();
        let mut cmd = child::command("editors_use_daemon_paths_and_keep_names_in_one_argument", root);
        home.apply(&mut cmd)
            .current_dir(root)
            .env("PATH", root.join("bin"))
            .env("TERMINAL", "kitty")
            .env("XDG_DATA_DIRS", root.join("empty"))
            .env("SK1LL_EDITOR_HOME", root.join("user"))
            .env("SK1LL_EDITOR_XDG_CONFIG_HOME", root.join("user/config"))
            .env("SK1LL_EDITOR_XDG_DATA_HOME", root.join("user/data"))
            .env("SK1LL_EDITOR_XDG_CACHE_HOME", "")
            .env("SK1LL_EDITOR_XDG_STATE_HOME", "")
            .env("SK1LL_EDITOR_RECORD", root.join("launch"));
        outcome(cmd.output().unwrap()).unwrap();
        return;
    };

    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    let repo = repo.canonicalize().unwrap();
    let names = ["my notes", "résumé", "a'\"b", "semi;colon", "$(touch nope)", "line\nbreak", "a\\b"];
    let mut entries = Vec::new();
    for name in names {
        let folder = repo.join("custom").join(name);
        write(&folder.join("SKILL.md"), "skill");
        entries.push(inventory(name, "personal", &folder));
    }
    let outside = root.join("outside");
    write(&outside.join("SKILL.md"), "outside");
    symlink(&outside, repo.join("escape")).unwrap();
    let escaped_file = repo.join("custom/escaped-file");
    fs::create_dir(&escaped_file).unwrap();
    symlink(outside.join("SKILL.md"), escaped_file.join("SKILL.md")).unwrap();
    let imported = repo.join("imported");
    fs::create_dir(&imported).unwrap();
    symlink(repo.join("custom/my notes"), imported.join("symlink")).unwrap();
    entries.extend([
        inventory("remote", "import", &repo.join("custom/my notes")),
        inventory("unmanaged", "unmanaged", &repo.join("custom/my notes")),
        inventory("gone", "personal", &repo.join("missing")),
        inventory("escape", "personal", &repo.join("escape")),
        inventory("escaped-file", "personal", &escaped_file),
        inventory("relative", "personal", Path::new("repo/custom/my notes")),
        inventory("import-symlink", "personal", &imported.join("symlink")),
    ]);
    let rule = repo.join("instructions/git.md");
    write(&rule, "Git");
    entries.push(inventory("git", "rule", &rule));

    let config = root.join("config/machine.toml");
    let daemon = DaemonStub::start(
        &root,
        ok([
            ("GET /status", status(&repo)),
            ("GET /skills", json!(entries)),
            ("GET /harnesses/config/path", json!(config)),
        ]),
    );
    let desktop = Desktop::new(&daemon.socket, &root.join("webview"));

    let code = root.join("My editor/bin/code");
    let terminal = root.join("bin/kitty");
    for editor in [&code, &terminal, &root.join("bin/xdg-open"), &root.join("bin/nvim")] {
        write(
            editor,
            r#"#!/bin/sh
printf '%s\0' "$HOME" "$XDG_CONFIG_HOME" "${XDG_CACHE_HOME-unset}" "${SK1LL_EDITOR_HOME-unset}" "$@" > "$SK1LL_EDITOR_RECORD.tmp"
/bin/mv "$SK1LL_EDITOR_RECORD.tmp" "$SK1LL_EDITOR_RECORD"
"#,
        );
        fs::set_permissions(editor, fs::Permissions::from_mode(0o755)).unwrap();
    }
    write(
        &root.join("user/data/applications/code.desktop"),
        &format!("[Desktop Entry]\nExec=\"{}\" --new-window %F\n", code.display()),
    );

    let editors = desktop.invoke("editors", json!({}));
    assert_eq!(editors["editors"][0], json!({"id":"code","name":"VS Code","kind":"gui"}));
    assert_eq!(editors["preferred_editor"], "code");
    assert!(
        editors["editors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e == &json!({"id":"nvim","name":"Neovim","kind":"terminal"}))
    );
    desktop.invoke("set_preferred_editor", json!({"editorId":"nvim"}));
    assert_eq!(desktop.invoke("editors", json!({"refresh":true}))["preferred_editor"], "nvim");

    for (item, hint) in [
        ("skill:remote", "Fork"),
        ("skill:unmanaged", "Adopt"),
        ("unmanaged:pdf", "Adopt"),
        ("skill:unknown", "no longer in Skills"),
        ("skill:gone", "does not exist"),
        ("skill:escape", "inside the repo"),
        ("skill:escaped-file", "inside the repo"),
        ("skill:import-symlink", "Fork"),
        ("skill:relative", "must be absolute"),
        ("skill:../pdf", "Invalid item name"),
        ("skill:/tmp/pdf", "Invalid item name"),
        ("skill:.", "Invalid item name"),
        ("skill:..", "Invalid item name"),
        ("skill:nul\0", "Invalid item name"),
        ("pdf", "Expected skill"),
    ] {
        let error = desktop.call("open_in_editor", json!({"editorId":"code","item":item})).unwrap_err();
        assert!(error["message"].as_str().unwrap().contains(hint), "{item:?}: {error}");
    }
    assert!(!root.join("launch").exists(), "rejected inventory entries never launch an editor");

    for name in names {
        let skill = format!("skill:{name}");
        let folder = repo.join("custom").join(name).canonicalize().unwrap();
        desktop.invoke("open_in_editor", json!({"editorId":"code","item":skill}));
        assert_eq!(editor_arguments(&root), ["--new-window", folder.to_str().unwrap()]);

        desktop.invoke("open_in_editor", json!({"editorId":"nvim","item":skill}));
        let args = editor_arguments(&root);
        let file = folder.join("SKILL.md");
        let file = file.to_str().unwrap();
        let nvim = root.join("bin/nvim");
        let nvim = nvim.to_str().unwrap();
        assert_eq!(args, ["--", nvim, file]);
        for (editor, destination) in [("file-manager", folder.to_str().unwrap()), ("default-app", file)] {
            desktop.invoke("open_in_editor", json!({"editorId":editor,"item":skill}));
            assert_eq!(editor_arguments(&root), [destination]);
        }
    }
    desktop.invoke("open_in_editor", json!({"editorId":"code","item":"rule:git"}));
    assert_eq!(editor_arguments(&root), ["--new-window", rule.canonicalize().unwrap().to_str().unwrap()]);

    desktop.invoke("open_machine_config", json!({"editorId":"code"}));
    assert_eq!(editor_arguments(&root), ["--new-window", config.canonicalize().unwrap().to_str().unwrap()]);
    assert_eq!(config.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert!(read(&config).starts_with("# "));
    write(&config, "id = \"box\"\n");
    desktop.invoke("open_machine_config", json!({"editorId":"code"}));
    editor_arguments(&root);
    assert_eq!(read(&config), "id = \"box\"\n");

    for (path, hint) in [(Path::new("relative.toml"), "must be absolute"), (root.as_path(), "is not a file")] {
        let socket_dir = tempfile::tempdir().unwrap();
        let daemon = DaemonStub::start(socket_dir.path(), ok([("GET /harnesses/config/path", json!(path))]));
        let desktop = Desktop::new(&daemon.socket, &socket_dir.path().join("webview"));
        let error = desktop.call("open_machine_config", json!({"editorId":"code"})).unwrap_err();
        assert!(error["message"].as_str().unwrap().contains(hint), "{error}");
    }
    assert!(!root.join("launch").exists());
}

#[test]
fn links_open_only_web_addresses_as_one_argument() {
    let Some(root) = child::dir() else {
        let home = Home::new();
        let root = home.path();
        let mut cmd = child::command("links_open_only_web_addresses_as_one_argument", root);
        home.apply(&mut cmd).env("PATH", root.join("bin"));
        outcome(cmd.output().unwrap()).unwrap();
        return;
    };
    let opener = root.join("bin/xdg-open");
    let record = root.join("opened");
    write(
        &opener,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\ncase \"$1\" in *fail*) echo 'no browser' >&2; exit 3;; esac\n",
            record.display()
        ),
    );
    fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
    let desktop = Desktop::new(&root.join("daemon.sock"), &root.join("webview"));

    for url in [
        "",
        "example.com",
        "/etc/passwd",
        "--help",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "data:text/html,hi",
        "ssh://git@example.com/repo",
        "vscode://file/tmp",
        "https://",
    ] {
        let error = desktop.call("open_url", json!({"url":url})).unwrap_err();
        assert_eq!(error["message"], "Only http and https links can be opened", "{url:?}");
    }
    assert!(!record.exists(), "a rejected link never reaches the browser");

    desktop.invoke("open_url", json!({"url":"https://github.com/a/b?x=1&y=$(id)#top"}));
    desktop.invoke("open_url", json!({"url":" HTTP://example.com/a b\n--help"}));
    assert_eq!(read(&record), "https://github.com/a/b?x=1&y=$(id)#top\nhttp://example.com/a%20b--help\n");
    let error = desktop.call("open_url", json!({"url":"https://example.com/fail"})).unwrap_err();
    assert_eq!(error["message"], "no browser");
}

#[test]
fn closing_asks_the_page_then_the_user_and_never_gets_stuck() {
    use EditState::*;
    let mut guard = Guard::default();
    assert_eq!(guard.requested(), Step::Close, "no page listens yet");
    assert_eq!(guard.answered(Clean), Step::Stay, "the page starts listening");

    assert_eq!(guard.requested(), Step::AskPage(1));
    assert_eq!(guard.requested(), Step::Stay, "one question at a time");
    assert_eq!(guard.answered(Dirty), Step::AskUser(Question::Unsaved));
    assert_eq!(guard.requested(), Step::Stay);
    assert_eq!(guard.timed_out(1), Step::Stay, "the page answered in time");
    assert_eq!(guard.decided(false), Step::Stay);

    assert_eq!(guard.requested(), Step::AskPage(2), "keeping the window asks again next time");
    assert_eq!(guard.timed_out(1), Step::Stay, "an earlier request's timeout");
    assert_eq!(guard.timed_out(2), Step::AskUser(Question::NotResponding));
    assert_eq!(guard.answered(Clean), Step::Stay, "too late: the user is being asked");
    assert_eq!(guard.decided(true), Step::Close);

    for (state, step) in [(Saving, Step::AskUser(Question::Saving)), (Clean, Step::Close)] {
        let mut guard = Guard::default();
        guard.answered(Dirty);
        assert_eq!(guard.requested(), Step::AskPage(1));
        assert_eq!(guard.answered(state), step);
    }
}

#[test]
fn window_size_is_remembered_and_fits_the_monitor() {
    let size = |width, height| Size { width, height };
    let min = size(800, 560);
    for (saved, area, expected) in [
        (size(1240, 820), Some(size(1920, 1080)), size(1240, 820)),
        (size(3000, 900), Some(size(1920, 1080)), size(1920, 900)),
        (size(10, 10), Some(size(1920, 1080)), min),
        (size(1240, 820), Some(size(640, 480)), min),
        (size(1240, 820), None, size(1240, 820)),
    ] {
        assert_eq!(saved.fit(min, area), expected);
    }

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("app/window.json");
    assert_eq!(Placement::load(&path), None);
    let placement = Placement { size: size(1240, 820), maximized: false };
    placement.save(&path).unwrap();
    assert_eq!(Placement::load(&path), Some(placement));
    write(&path, "{\"width\":-1");
    assert_eq!(Placement::load(&path), None);

    // Maximizing keeps the size to return to, whichever of the size and the state comes first.
    for events in [vec![(size(1920, 1050), false), (size(1920, 1050), true)], vec![(size(1920, 1050), true)]] {
        let mut tracker = Tracker::new(placement);
        tracker.observe(size(1000, 700), false);
        for (size, maximized) in events {
            tracker.observe(size, maximized);
        }
        assert_eq!(tracker.placement(), Placement { size: size(1000, 700), maximized: true });
        tracker.observe(size(1000, 700), false);
        assert_eq!(tracker.placement(), Placement { size: size(1000, 700), maximized: false });
    }
}

#[test]
fn a_second_launch_passes_on_the_launchers_activation_token() {
    use sk1ll_gui::window::{activation_token, arguments_with_token};
    let os = |args: &[&str]| args.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
    for (args, token, expected) in [
        (&["--x"][..], Some("abc_TIME1"), Some(&["--x", "--activation-token=abc_TIME1"][..])),
        (&[], None, None),
        (&[], Some(""), None),
        // Started again already: never a second time.
        (&["--activation-token=old"], Some("abc"), None),
    ] {
        assert_eq!(arguments_with_token(&os(args), token.map(Into::into)), expected.map(os));
    }
    let received = ["sk1ll-gui", "--activation-token=abc_TIME1"].map(String::from);
    assert_eq!(activation_token(&received), Some("abc_TIME1"));
    assert_eq!(activation_token(&received[..1]), None);
}

#[test]
fn each_daemon_socket_has_its_own_app_instance() {
    let id = |socket: &str| instance_id("app.example", Path::new(socket));
    assert_eq!(id("/run/user/1000/sk1ll/daemon.sock"), id("/run/user/1000/sk1ll/daemon.sock"));
    assert_ne!(id("/run/user/1000/sk1ll/daemon.sock"), id("/tmp/dev/alpha/daemon.sock"));
    let key = id("/x").strip_prefix("app.example.s").unwrap().to_owned();
    assert!(key.len() == 16 && key.chars().all(|c| c.is_ascii_hexdigit()), "{key}");
}

fn inventory(name: &str, kind: &str, path: &Path) -> Value {
    let prefix = if kind == "rule" { "rule" } else { "skill" };
    json!({"name":name,"item":format!("{prefix}:{name}"),"type":kind,"description":null,"draft":null,
        "in_baseline":true,"path":path,"enabled_harnesses":[],"clashes_with_repo":false,"variants":[]})
}

#[track_caller]
fn editor_arguments(root: &Path) -> Vec<String> {
    let record = root.join("launch");
    let bytes = (0..200)
        .find_map(|_| {
            let result = fs::read(&record);
            if matches!(&result, Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
                std::thread::sleep(Duration::from_millis(10));
                return None;
            }
            Some(result.unwrap())
        })
        .expect("editor did not launch");
    fs::remove_file(record).unwrap();
    let output = String::from_utf8(bytes).unwrap();
    let mut args = output.split_terminator('\0');
    assert_eq!(args.next(), root.join("user").to_str());
    assert_eq!(args.next(), root.join("user/config").to_str());
    assert_eq!(args.next(), Some("unset"), "the sandbox cache path was removed");
    assert_eq!(args.next(), Some("unset"), "editor override variables were removed");
    args.map(str::to_owned).collect()
}
