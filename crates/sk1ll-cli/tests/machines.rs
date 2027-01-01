mod common;

use std::{
    fs,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    extract::{Request, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde_json::{Value, json};
use sk1ll_testkit::{Harness, Machine, Skill, outcome, write};

use common::{BIN, RunningDaemon, command, command_for, failure, other_repo, path, run, run_on, runtime, with_pdf};

#[test]
fn another_repos_daemon_refuses_writes_and_allows_previews() {
    let machine = with_pdf();
    let other = other_repo(&machine);
    let daemon = runtime().block_on(RunningDaemon::start(&machine, &other));
    let error = run_on(&machine, &daemon.socket, &["sync"]).unwrap_err();
    assert!(error.contains(&format!("the sk1ll daemon manages {}", other.display())), "{error}");
    let deployed = machine.root().join("h");
    let web = sk1ll_testkit::read(&deployed.join("web/SKILL.md"));
    assert!(!deployed.join("pdf").exists());
    let plan = run_on(&machine, &daemon.socket, &["sync", "--dry-run"]).unwrap();
    assert!(plan.contains("pdf"), "{plan}");
    assert!(!deployed.join("pdf").exists());
    assert_eq!(sk1ll_testkit::read(&deployed.join("web/SKILL.md")), web);

    let target = machine.root().join("new-repo");
    let error = run_on(&machine, &daemon.socket, &["init", path(&target)]).unwrap_err();
    assert!(error.contains("the sk1ll daemon manages") && error.contains("new-repo"), "{error}");
    assert!(!target.exists());
}

/// `init` through a daemon waiting for its repo sets up as `init` without
/// one does: the config directory an environment variable points at is
/// added only on a Machine without the machine.toml the daemon manages.
#[test]
fn init_through_a_daemon_adds_a_config_directory_only_without_a_machine_toml() {
    for configured in [true, false] {
        let machine = Machine::new();
        let dir = machine.home.path().join(".claude_2");
        fs::create_dir_all(&dir).unwrap();
        fs::remove_dir_all(machine.repo.root()).unwrap();
        if !configured {
            fs::remove_file(machine.machine_toml()).unwrap();
        }
        let before = fs::read_to_string(machine.machine_toml()).ok();
        let daemon = runtime().block_on(RunningDaemon::start(&machine, machine.repo.root()));
        let mut init = command_for(&machine, machine.repo.root(), &daemon.socket, &["init"]);
        outcome(init.env("CLAUDE_CONFIG_DIR", &dir).output().unwrap()).unwrap();
        assert!(machine.repo.root().join(".git").exists());
        let text = fs::read_to_string(machine.machine_toml()).ok();
        match configured {
            true => assert_eq!(text, before),
            false => {
                let added = format!("[harnesses.claude_2]\npreset = \"claude\"\nhome = \"{}\"\n", dir.display());
                assert_eq!(text, Some(added))
            }
        }
    }
}

/// The pretend SSH of a Machine: its one host is `laptop`, whose key may run
/// nothing but `sk1ll peer serve`.
fn ssh_to(from: &Machine, laptop: &Machine) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let mut serve = laptop.home.command(BIN);
    serve.env("SK1LL_DAEMON_SOCKET", laptop.home.path().join("run/daemon.sock"));
    let env: Vec<String> =
        serve.get_envs().filter_map(|(key, value)| Some(format!("{}='{}'", key.to_str()?, value?.to_str()?))).collect();
    let script = from.root().join("ssh");
    let line = format!("#!/bin/sh\nexec env {} '{BIN}' peer serve\n", env.join(" "));
    write(&script, &line);
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    script
}

fn named(id: &str) -> Machine {
    let machine = Machine::new();
    let text = fs::read_to_string(machine.machine_toml()).unwrap();
    fs::write(machine.machine_toml(), text.replace("id = \"test\"", &format!("id = \"{id}\""))).unwrap();
    machine
}

fn add_harness(machine: &Machine, name: &str) -> std::path::PathBuf {
    let skills = machine.root().join(name);
    let mut text = fs::read_to_string(machine.machine_toml()).unwrap();
    text.push_str(&Harness::copy(name, &skills).toml());
    fs::write(machine.machine_toml(), text).unwrap();
    skills
}

/// Two Machines, linked with the `peer` commands alone: the empty one gets
/// the repo and reviews its harnesses, commits go both ways, and either
/// lets the other manage its Assignment, or not.
#[test]
fn two_machines_are_linked_and_managed_from_the_command_line() {
    let (desktop, laptop) = (named("desktop"), named("laptop"));
    add_harness(&desktop, "desk");
    let lab = add_harness(&laptop, "lab");
    desktop.repo.skill(Skill::new("pdf").description(None).body("PDFs."));
    run(&desktop, &["commit", "--all"]).unwrap();
    fs::remove_dir_all(laptop.repo.root()).unwrap();
    assert!(run(&desktop, &["peer", "add", "laptop", "--yes"]).unwrap_err().contains("needs the running sk1ll daemon"));

    let rt = runtime();
    let ssh = ssh_to(&desktop, &laptop);
    let here = rt.block_on(RunningDaemon::start_with(&desktop, desktop.repo.root(), &[("SK1LL_SSH", &ssh)]));
    let there = rt.block_on(RunningDaemon::start(&laptop, laptop.repo.root()));
    let on_desktop = |args: &[&str]| run_on(&desktop, &here.socket, args);
    let on_laptop = |args: &[&str]| run_on(&laptop, &there.socket, args);
    let until = |holds: &dyn Fn() -> bool| {
        rt.block_on(sk1ll_testkit::eventually(|| {
            let held = holds();
            async move { held.then_some(()) }
        }))
    };

    assert!(on_desktop(&["peer"]).unwrap().contains("no linked Machines"));
    let checked = on_desktop(&["peer", "check", "laptop"]).unwrap();
    assert!(checked.contains("laptop answers") && !checked.contains("FAILED"), "{checked}");
    // A login without a runtime directory finds the daemon all the same.
    let mut bare = command(&laptop, &["peer"]);
    let bare = outcome(bare.env_remove("XDG_RUNTIME_DIR").env_remove("SK1LL_DAEMON_SOCKET").output().unwrap()).unwrap();
    assert!(bare.contains("no linked Machines"), "{bare}");
    let error = on_desktop(&["peer", "add", "laptop"]).unwrap_err();
    assert!(error.contains("requires terminal confirmation or `--yes`"), "{error}");
    let asked = on_desktop(&["peer", "add", "laptop", "--yes"]).unwrap();
    assert!(asked.contains("laptop has no skills repo and gets this Machine's"), "{asked}");
    assert!(asked.contains("`sk1ll peer accept desktop`"), "{asked}");
    let code = asked.lines().find_map(|l| l.split_once("with the code ")).unwrap().1;
    until(&|| on_laptop(&["peer"]).unwrap().contains("desktop"));
    let listed = on_laptop(&["peer", "list"]).unwrap();
    assert!(listed.contains(&format!("asks to be linked, with the code {code}")), "{listed}");
    let error = on_laptop(&["peer", "accept", "desktop"]).unwrap_err();
    assert!(error.contains("requires terminal confirmation"), "{error}");
    let accepted = on_laptop(&["peer", "accept", "desktop", "--yes"]).unwrap();
    assert!(accepted.contains(code) && accepted.contains("linked desktop"), "{accepted}");

    until(&|| laptop.repo.root().join("personal/pdf/SKILL.md").is_file());
    until(&|| on_laptop(&["status"]).unwrap().contains("sk1ll harnesses confirm"));
    assert!(!lab.join("pdf").exists(), "not before the user confirmed the harnesses");
    on_laptop(&["harnesses", "confirm", "--yes"]).unwrap();
    assert!(lab.join("pdf/SKILL.md").is_file());
    on_laptop(&["new", "skill", "web"]).unwrap();
    on_laptop(&["commit", "web"]).unwrap();
    until(&|| desktop.root().join("desk/web/SKILL.md").is_file());
    let status = on_desktop(&["status"]).unwrap();
    assert!(status.contains("linked: laptop") && status.contains("connected"), "{status}");

    // Another way there needs no new agreement. This SSH answers at every name.
    let added = on_desktop(&["peer", "add", "laptop.lan", "--yes"]).unwrap();
    assert!(added.contains("linked already; it is now reached there too"), "{added}");
    let order = on_desktop(&["peer", "reach", "laptop", "laptop.lan", "laptop"]).unwrap();
    assert!(order.contains("reached at laptop.lan, then laptop"), "{order}");
    until(&|| on_desktop(&["peer"]).unwrap().contains("laptop.lan, in use"));
    let checked = on_desktop(&["peer", "check", "laptop"]).unwrap();
    assert_eq!(checked.matches("laptop answers").count(), 2, "{checked}");
    on_desktop(&["peer", "reach", "laptop", "laptop"]).unwrap();
    until(&|| on_desktop(&["peer"]).unwrap().contains("connected"));
    assert!(on_desktop(&["peer", "tailnet"]).unwrap_err().contains("Tailscale isn't installed here"));

    // Without SSH, where the other one listens.
    assert!(on_laptop(&["peer", "listen"]).unwrap().contains("over SSH only"));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let listens = on_laptop(&["peer", "listen", &format!("127.0.0.1:{port}")]).unwrap();
    let direct = format!("sk1ll://127.0.0.1:{port}");
    assert!(listens.contains(&format!("`sk1ll peer add {direct}`")), "{listens}");
    let added = on_desktop(&["peer", "add", &direct]).unwrap();
    assert!(added.contains("now reached there first"), "{added}");
    until(&|| on_desktop(&["peer"]).unwrap().contains(&format!("{direct}, in use")));
    let checked = on_desktop(&["peer", "check", "laptop"]).unwrap();
    assert!(checked.contains("it knows the link with this Machine") && !checked.contains("FAILED"), "{checked}");
    assert!(on_laptop(&["peer", "listen", "--off"]).unwrap().contains("over SSH only"));
    let error = on_desktop(&["peer", "check", &direct]).unwrap_err();
    assert!(error.contains("FAILED  a daemon listens there") && error.contains("sk1ll peer listen"), "{error}");
    on_desktop(&["peer", "reach", "laptop", "laptop"]).unwrap();
    until(&|| on_desktop(&["peer"]).unwrap().contains("connected"));

    // Another Machine answers there by now, one that could be linked as well.
    let tower = named("tower");
    fs::remove_dir_all(tower.repo.root()).unwrap();
    let stray = rt.block_on(RunningDaemon::start(&tower, tower.repo.root()));
    ssh_to(&desktop, &tower);
    let error = on_desktop(&["peer", "check", "laptop"]).unwrap_err();
    assert!(
        error.contains("another Machine answers at laptop: tower (") && error.contains(", not laptop ("),
        "{error}"
    );
    assert!(error.contains("FAILED  it is the linked Machine") && !error.contains("tower answers"), "{error}");
    let whoever = on_desktop(&["peer", "check", "tower.lan"]).unwrap();
    assert!(whoever.contains("tower answers") && !whoever.contains("FAILED"), "{whoever}");
    ssh_to(&desktop, &laptop);
    drop(stray);

    let off = ["assign", "lab", "skill", "pdf", "off", "--machine", "laptop"];
    let error = on_desktop(&off).unwrap_err();
    assert!(error.contains("`sk1ll peer allow desktop`"), "{error}");
    assert!(on_laptop(&["peer", "allow", "desktop"]).unwrap().contains("may now change"));
    until(&|| on_desktop(&["peer"]).unwrap().contains("this Machine may change its Assignment"));
    let head = desktop.repo.head();
    // Its report may lag behind the commit above; a stale write is refused, never merged.
    until(&|| on_desktop(&off).is_ok());
    assert!(!lab.join("pdf").exists());
    until(&|| on_desktop(&off).is_ok_and(|out| out.contains("(already)")));
    for (args, expected) in [
        (&["assign", "desk", "--all", "on", "--machine", "laptop"][..], "laptop has no harness `desk`; it has lab"),
        (&["assign", "lab", "--all", "on", "--machine", "gone"], "no linked Machine `gone`"),
    ] {
        let error = on_desktop(args).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let copied = on_desktop(&["assign", "desk", "--copy-from", "lab", "--from", "laptop"]).unwrap();
    assert!(copied.contains("desk: lab's Assignment on laptop"), "{copied}");
    assert!(!desktop.root().join("desk/pdf").exists() && desktop.root().join("desk/web").is_dir());
    until(&|| on_desktop(&["assign", "lab", "--all", "on", "--machine", "laptop"]).is_ok());
    assert!(lab.join("pdf/SKILL.md").is_file());
    assert_eq!((desktop.repo.head(), laptop.repo.head()), (head.clone(), head), "an Assignment is no commit");

    on_laptop(&["collection", "create", "Docs", "web"]).unwrap();
    let docs = ["collection", "off", "docs", "--harness", "lab", "--machine", "laptop", "--clear-items"];
    until(&|| on_desktop(&docs).is_ok());
    assert!(!lab.join("web").exists() && lab.join("pdf").exists());
    // `--all` turns the collection with everything, and `web` goes on following it.
    until(&|| on_desktop(&["assign", "lab", "--all", "on", "--machine", "laptop"]).is_ok());
    assert!(lab.join("web/SKILL.md").is_file());
    let saved = sk1ll_core::Assignment::load(&laptop.assignment()).unwrap();
    let set = saved.harness("lab");
    assert_eq!((set.collections.values().collect::<Vec<_>>(), set.skills.len()), (vec![&true], 1), "{set:?}");

    on_laptop(&["peer", "disallow", "desktop"]).unwrap();
    until(&|| on_desktop(&off).is_err_and(|e| e.contains("peer allow")));
    drop(there);
    until(&|| on_desktop(&["peer"]).unwrap().contains("offline, last seen"));
    let error = on_desktop(&["peer", "check", "laptop"]).unwrap_err();
    assert!(error.contains("the sk1ll Daemon isn't running there"), "{error}");
    let error = on_desktop(&off).unwrap_err();
    assert!(error.contains("isn't connected"), "{error}");
    let removed = on_desktop(&["peer", "remove", "laptop"]).unwrap();
    assert!(removed.contains("ended the link") && removed.contains("authorized_keys"), "{removed}");
    assert!(on_desktop(&["peer"]).unwrap().contains("no linked Machines"));
}

/// Without a daemon there, the caller is told so in the protocol's words.
#[test]
fn peer_serve_answers_without_a_daemon() {
    let machine = with_pdf();
    let out = command(&machine, &["peer", "serve"]).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success(), "{}", sk1ll_testkit::text(&out));
    assert!(String::from_utf8_lossy(&out.stdout).contains("the sk1ll Daemon isn't running there"));
}

type Requests = Arc<Mutex<Vec<(String, String, Value)>>>;
type Replies = Arc<Vec<(&'static str, StatusCode, Value)>>;

/// A daemon substitute for responses that would otherwise require injecting a race or I/O failure.
struct DaemonStub {
    _runtime: tokio::runtime::Runtime,
    requests: Requests,
}

impl DaemonStub {
    fn start(socket: &Path, replies: Vec<(&'static str, StatusCode, Value)>) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let requests = Requests::default();
        let router = Router::new().fallback(respond).with_state((requests.clone(), Arc::new(replies)));
        let listener = {
            let _entered = runtime.enter();
            tokio::net::UnixListener::bind(socket).unwrap()
        };
        runtime.spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { _runtime: runtime, requests }
    }
}

async fn respond(State((requests, replies)): State<(Requests, Replies)>, request: Request) -> impl IntoResponse {
    let (parts, body) = request.into_parts();
    let path = parts.uri.to_string();
    let bytes = axum::body::to_bytes(body, 4096).await.unwrap();
    let body = if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes).unwrap() };
    requests.lock().unwrap().push((parts.method.to_string(), path.clone(), body));
    let key = format!("{} {path}", parts.method);
    replies
        .iter()
        .find(|(name, _, _)| *name == key)
        .map(|(_, status, value)| (*status, Json(value.clone())))
        .unwrap_or((StatusCode::NOT_FOUND, Json(json!({"error": format!("unexpected {key}")}))))
}

fn status(machine: &Machine) -> Value {
    json!({"machine_id":"work", "repo_ready":true, "repo":machine.repo.root(), "headline":"in_sync",
        "assignment_revision":2, "report":{}, "draft_commit_complete":false})
}

#[test]
fn assign_all_reports_the_saved_revision_even_when_placement_fails() {
    let machine = with_pdf();
    let socket = machine.root().join("stub.sock");
    let daemon = DaemonStub::start(
        &socket,
        vec![
            ("GET /status", StatusCode::OK, status(&machine)),
            ("GET /harnesses", StatusCode::OK, json!([{"name":"h","harness":{},"origin":"local"}])),
            (
                "POST /assignment/harness/h",
                StatusCode::OK,
                json!({
                    "assignment":{"harnesses":{}},"revision":9,
                    "errors":["could not place pdf","could not place style"],
                }),
            ),
        ],
    );
    let out = command_for(&machine, machine.repo.root(), &socket, &["assign", "h", "--all", "on"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("Assignment of work was saved at revision 9"));
    let stderr = failure(out);
    assert!(stderr.contains("could not place pdf") && stderr.contains("could not place style"), "{stderr}");
    assert_eq!(
        daemon.requests.lock().unwrap()[2],
        ("POST".into(), "/assignment/harness/h".into(), json!({"enabled":true}))
    );
}

#[test]
fn only_a_missing_or_refused_socket_means_no_daemon() {
    let machine = with_pdf();
    let socket = machine.root().join("daemon.sock");
    let args = ["assign", "h", "skill", "pdf", "off"];
    let daemon = DaemonStub::start(&socket, vec![("GET /status", StatusCode::INTERNAL_SERVER_ERROR, json!("oops"))]);
    let error = run_on(&machine, &socket, &args).unwrap_err();
    assert!(error.contains("cannot talk to the sk1ll daemon"), "{error}");
    assert!(!machine.assignment().exists());
    drop(daemon);

    assert!(socket.exists(), "the closed listener leaves a refused socket");
    run_on(&machine, &socket, &args).unwrap();
    assert!(machine.assignment().exists());
    fs::remove_file(&socket).unwrap();
    run_on(&machine, &socket, &["assign", "h", "skill", "pdf", "on"]).unwrap();
}
