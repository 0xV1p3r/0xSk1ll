//! `sk1ll`: a client of the daemon's local API (see ADR 0008). Every
//! command that reads or changes the repo, the harnesses or the Assignment
//! goes through the running daemon when it manages the repo, else through an
//! engine started in this process for the command ([`session::Session`]):
//! the same engine, reconcile and local API, bound to no socket.

#[cfg(not(unix))]
compile_error!("sk1ll needs Unix: it runs the daemon's engine, which uses Unix sockets and file APIs");

use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use sk1ll_core::recovery::{Source, State};
use sk1ll_core::{ImportState, MachineConfig, Origin, Repo};
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{
    AddImportRequest, ChangeKind, CloneRequest, CommitRequest, ConflictKind, ConflictTarget, ConflictView,
    ContentEntry, ContentType, CreateItemRequest, DeleteItemRequest, Fresh, ImportChangesQuery, ImportName,
    ImportsUpdated, ItemQuery, PlacementView, PlannedChange, PullKeepRequest, PullResult, RelationKind,
    RemoveImportRequest, RenameItemRequest, ResolveImportRequest, RestoreRequest, ReviewedDraftItem, SyncPreviewQuery,
    SyncRequest, UpdateImportsRequest,
};

use session::Session;

// A closed output pipe must not unwind or terminate an in-process engine.
macro_rules! print {
    ($($arg:tt)*) => { crate::write_output(std::io::stdout().lock(), format_args!($($arg)*)) };
}
macro_rules! println {
    () => { print!("\n") };
    ($($arg:tt)*) => { print!("{}\n", format_args!($($arg)*)) };
}
macro_rules! eprintln {
    ($($arg:tt)*) => { crate::write_output(std::io::stderr().lock(), format_args!("{}\n", format_args!($($arg)*))) };
}

mod activity;
mod assign;
mod assignment_history;
mod backup;
mod collection;
mod explain;
mod harnesses;
mod history;
mod library;
mod lint;
mod peer;
mod portable;
mod recover;
mod related;
mod relations;
mod release_check;
mod resolve;
mod search;
mod session;
mod setup;
mod tag;

#[derive(Parser)]
#[command(
    name = "sk1ll",
    version = sk1ll_core::VERSION,
    about = "0xSk1ll manages agent skills and instructions and syncs them across machines and harnesses"
)]
struct Cli {
    /// Skills repo (default: nearest sk1ll.toml above cwd, else ~/.local/share/sk1ll/repo)
    #[arg(long, global = true, env = "SK1LL_REPO")]
    repo: Option<PathBuf>,
    /// Machine-local harness config (default: ~/.config/sk1ll/machine.toml)
    #[arg(long, global = true, env = "SK1LL_MACHINE_CONFIG")]
    machine_config: Option<PathBuf>,
    /// Assignment file (default: ~/.local/state/sk1ll/assignment.json)
    #[arg(long, global = true, env = "SK1LL_ASSIGNMENT")]
    assignment: Option<PathBuf>,
    /// The daemon's local API socket (default: $XDG_RUNTIME_DIR/sk1ll/daemon.sock)
    #[arg(long, global = true, hide = true, env = "SK1LL_DAEMON_SOCKET")]
    daemon_socket: Option<PathBuf>,
    /// What the daemon remembers across restarts; its identity and links are kept beside it
    #[arg(long, global = true, hide = true, env = "SK1LL_DAEMON_STATE")]
    daemon_state: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List harness and recovery conflicts
    Conflicts,
    /// Inspect or resolve recovered content
    Recover {
        #[command(subcommand)]
        command: RecoverCmd,
    },
    /// Create a new skills repo
    Init { path: Option<PathBuf> },
    /// Take the skills repo from a Git remote, which becomes this Machine's backup
    #[command(after_help = "What a clone brings back: every pushed commit. What it can't: Drafts, unpushed commits, \
                            Assignments, linked Machines and recovery entries of the Machine that pushed them.")]
    Clone {
        /// Any URL or path `git clone` takes
        url: String,
    },
    /// List skills and instruction rules in the repo
    List(library::ListArgs),
    /// List this Machine's favorites, or make items favorites
    Favorite(library::FavoriteArgs),
    /// List the pinned items, or pin items to the top of this Machine's Library
    Pin(library::PinArgs),
    /// List, save, run or delete this Machine's saved searches
    Searches(library::SearchesArgs),
    /// Check Skills, Imports and Rules for malformed metadata, broken references and missing files
    Lint(lint::LintArgs),
    /// Explain why an item is, or isn't, in this Machine's harnesses
    Explain(explain::ExplainArgs),
    /// Search names, descriptions, tags and file contents of the repo's items and Unmanaged skills
    Search(search::SearchArgs),
    /// List, add or remove the tags of Skills, Imports and Rules, in the Draft
    Tag(tag::TagArgs),
    /// Group Skills, Imports and Rules into collections, and turn those on or off per harness
    #[command(after_help = collection::HELP)]
    Collection {
        #[command(subcommand)]
        command: collection::CollectionCmd,
    },
    /// Show what an item requires, recommends and mentions, what needs it, and where that isn't met
    Relations(relations::RelationsArgs),
    /// List, add or remove what an item doesn't work without, in the Draft
    #[command(after_help = relations::REQUIRES_HELP)]
    Requires(relations::DeclareArgs),
    /// List, add or remove what an item works better with, in the Draft
    #[command(after_help = relations::RECOMMENDS_HELP)]
    Recommends(relations::DeclareArgs),
    /// Open a personal Skill or Rule in $VISUAL or $EDITOR
    Edit { name: String },
    /// Import a skill from a link (GitHub repo, folder or file), github:owner/repo, git URL or local path
    #[command(after_help = "Examples:\n  sk1ll add https://github.com/owner/repo/tree/main/skills/pdf\n  \
                            sk1ll add --list https://github.com/owner/repo\n  \
                            sk1ll add github:owner/repo --path skills/pdf --ref v1.2")]
    Add {
        #[arg(value_name = "LINK")]
        source: String,
        /// Subdirectory containing SKILL.md (default: the link's)
        #[arg(long)]
        path: Option<String>,
        /// Branch, tag or commit (default: the link's, else HEAD). If the link names a ref, they must agree
        /// unless --path is given too
        #[arg(long = "ref")]
        git_ref: Option<String>,
        /// Local name (default: last path segment or repo name)
        #[arg(long)]
        name: Option<String>,
        /// List the skills the link leads to, without adding any
        #[arg(long, conflicts_with = "name")]
        list: bool,
        /// Also import these skills, which it mentions, from the same source
        #[arg(long, value_name = "NAME", value_delimiter = ',', conflicts_with = "list")]
        with: Vec<String>,
        /// With --with: declare that it requires them
        #[arg(long, requires = "with")]
        require: bool,
    },
    /// Re-fetch imports and update the lockfile
    Update {
        name: Option<String>,
        /// Overwrite local edits to vendored imports
        #[arg(long)]
        force: bool,
        /// Show upstream commits and changed files for one import
        #[arg(long, requires = "name", conflicts_with = "force")]
        dry_run: bool,
    },
    /// Remove an import (`sk1ll delete` deletes a personal skill or rule)
    Remove {
        name: String,
        /// Discard local edits or remove files for an unrecorded import
        #[arg(long)]
        force: bool,
        /// Remove it even if another item requires it
        #[arg(long, short)]
        yes: bool,
    },
    /// Create a personal skill or rule in the Draft
    #[command(
        after_help = "Examples:\n  sk1ll new skill code-review --description 'Review a change'\n  sk1ll new rule commits"
    )]
    New {
        kind: Kind,
        name: String,
        /// The skill's or rule's description (its frontmatter)
        #[arg(long)]
        description: Option<String>,
    },
    /// Delete a personal skill or rule in the Draft (`sk1ll remove` removes an import)
    #[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>")]
    Delete {
        item: String,
        /// Delete without asking for confirmation
        #[arg(long, short)]
        yes: bool,
    },
    /// Rename a personal skill or rule in the Draft; it keeps its Item ID, and with it its Assignment
    #[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>")]
    Rename {
        item: String,
        #[arg(value_name = "NEW_NAME")]
        to: String,
    },
    /// Turn an import into a personal skill you can edit
    Fork { name: String },
    /// Show import drift and pending sync actions
    Status,
    /// Link/copy skills and write instructions into harnesses
    Sync {
        #[arg(long)]
        dry_run: bool,
        /// Overwrite or remove hand-edited managed instruction blocks, skill copies, and rule files
        #[arg(long)]
        force: bool,
    },
    /// List this machine's draft: uncommitted changes, per skill/rule
    Draft,
    /// Show a draft item's changes against the baseline
    #[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>, manifest, other:<path>")]
    Diff { item: String },
    /// Commit draft items as the new baseline
    #[command(after_help = "Items: a skill or rule name, or skill:<name>, rule:<name>, manifest, other:<path>")]
    Commit {
        #[arg(conflicts_with = "all")]
        items: Vec<String>,
        /// Commit every draft item
        #[arg(long)]
        all: bool,
        /// Commit message (default: "commit <items> from <machine>")
        #[arg(short, long)]
        message: Option<String>,
        /// Commit author, "Name <email>" (default: git's identity, else the machine id)
        #[arg(long)]
        author: Option<String>,
        /// Push to the backup afterwards
        #[arg(long)]
        push: bool,
    },
    /// Give each item that shares an Item ID, or has none, a fresh one in the Draft
    RepairIds,
    /// Push commits to the Git backup
    Push,
    /// Discard draft items, returning them to the baseline
    Restore {
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        items: Vec<String>,
        /// Discard the whole draft
        #[arg(long)]
        all: bool,
        /// Don't ask for confirmation (with --all)
        #[arg(long, short)]
        yes: bool,
    },
    /// Fetch newer commits from the Git backup and apply them, keeping the draft on top
    Pull {
        /// When Blocked: keep your version of these clashing items (each whole file, over the other change)
        #[arg(long, num_args = 1.., value_name = "ITEM", conflicts_with = "keep_all")]
        keep: Vec<String>,
        /// When Blocked: keep your version of every clashing item
        #[arg(long)]
        keep_all: bool,
    },
    /// Show or change the optional Git backup
    Backup {
        #[command(subcommand)]
        command: Option<backup::BackupCmd>,
    },
    /// Link other Machines over SSH, or list the linked ones
    Peer {
        #[command(subcommand)]
        command: Option<peer::PeerCmd>,
    },
    /// Merge a history that diverged from this Machine's
    Resolve(resolve::ResolveArgs),
    /// Copy a conflicting harness copy back into the repo as a draft change
    Adopt { harness: String, name: String },
    /// Print the instruction files a harness would receive
    Render { harness: String },
    /// List the harnesses sync writes into (detected presets + machine.toml), or change them
    Harnesses {
        /// Also list disabled harnesses, and presets a newer sk1ll added that are off until enabled
        #[arg(long)]
        all: bool,
        #[command(subcommand)]
        command: Option<harnesses::HarnessCmd>,
    },
    /// Turn a skill or rule on/off for a harness, or set its defaults
    #[command(
        after_help = "Examples:\n  sk1ll assign claude skill pdf off\n  sk1ll assign codex --default-skills off\n  \
                      sk1ll assign kiro --all off   # then `sk1ll sync` takes out what sk1ll placed there\n  \
                      sk1ll assign claude_2 --copy-from claude   # both defaults and every toggle\n  \
                      sk1ll assign claude skill pdf on --machine laptop"
    )]
    Assign {
        harness: String,
        kind: Option<Kind>,
        name: Option<String>,
        state: Option<Switch>,
        /// Whether newly appearing skills are enabled
        #[arg(long, value_name = "on|off")]
        default_skills: Option<Switch>,
        /// Whether newly appearing rules are enabled
        #[arg(long, value_name = "on|off")]
        default_rules: Option<Switch>,
        /// Every skill and rule in the repo, and both defaults
        #[arg(long, value_name = "on|off", conflicts_with_all = ["kind", "default_skills", "default_rules"])]
        all: Option<Switch>,
        /// Give the harness this other harness's Assignment: both defaults and every toggle, replacing its own
        #[arg(long, value_name = "HARNESS", conflicts_with_all = ["kind", "default_skills", "default_rules", "all"])]
        copy_from: Option<String>,
        /// With --copy-from: the linked Machine that harness is on (default: the one changed)
        #[arg(long, value_name = "MACHINE", requires = "copy_from")]
        from: Option<String>,
        /// A linked Machine, connected and allowing it, whose Assignment to change (default: this Machine)
        #[arg(long)]
        machine: Option<String>,
        /// Turn off even what an item that stays on requires
        #[arg(long, short)]
        yes: bool,
    },
    /// Show an item's commits across renames, compare revisions, or bring one back into the Draft
    History(history::HistoryArgs),
    /// Show what happened on this Machine, newest first
    #[command(after_help = activity::HELP)]
    Activity(activity::ActivityArgs),
    /// What changed this Machine's Assignment; compare, undo and restore it
    Assignments {
        #[command(subcommand)]
        command: assignment_history::AssignmentsCmd,
    },
    /// Export this Machine's configuration to a file, or restore one
    Config {
        #[command(subcommand)]
        command: portable::ConfigCmd,
    },
    /// Set up this machine step by step: a new repo, one from a Git remote, or another Machine's
    Setup,
    /// Run the daemon in the foreground (what systemd runs)
    Daemon,
    /// Generate shell completions
    Completions { shell: clap_complete::Shell },
}

#[derive(Subcommand)]
enum RecoverCmd {
    /// List recovery entries: their id, item, harness (or `pull`), age and whether they changed
    List(recover::ListArgs),
    /// Put an entry's content back (into the repo as a Draft change, or a block file into its harness).
    /// Several, or a group, after a preview and asking
    Adopt(recover::AdoptArgs),
    /// Delete an entry and its content for good, or every entry with `--all`. Several, or a group, after a preview and
    /// asking
    Discard(recover::DiscardArgs),
    /// Copy entries into a new directory, with a manifest; they stay in recovery
    Export(recover::ExportArgs),
    /// Dismiss the notes an interrupted keep left (those with no recovery entry to adopt)
    DismissNotes,
}

impl Cmd {
    /// Only reads: a preview or a listing, which changes nothing on disk,
    /// not even what a reconcile would bring in line, so it runs beside
    /// another engine (see [`session::Session`]). Without a daemon, the
    /// Draft, the conflicts and the recovery area are planned in memory.
    fn reads_only(&self) -> bool {
        matches!(
            self,
            Self::Status
                | Self::Render { .. }
                | Self::Sync { dry_run: true, .. }
                | Self::List(_)
                | Self::Lint(_)
                | Self::Explain(_)
                | Self::Search(_)
                | Self::Relations(_)
                | Self::Activity(_)
                | Self::Diff { .. }
                | Self::Edit { .. }
                | Self::Harnesses { command: None, .. }
                | Self::Backup { command: None }
                | Self::Draft
                | Self::Conflicts
                | Self::Recover { command: RecoverCmd::List(_) }
                | Self::Recover { command: RecoverCmd::Adopt(recover::AdoptArgs { dry_run: true, .. }) }
                | Self::Recover { command: RecoverCmd::Discard(recover::DiscardArgs { dry_run: true, .. }) }
        ) || matches!(self, Self::Tag(args) if args.only_lists())
            || matches!(self, Self::Collection { command } if command.reads_only())
            || matches!(self, Self::Favorite(args) if args.only_lists())
            || matches!(self, Self::Pin(args) if args.only_lists())
            || matches!(self, Self::Searches(args) if args.only_reads())
            || matches!(self, Self::Requires(args) | Self::Recommends(args) if args.only_lists())
            || matches!(self, Self::Assignments { command } if command.reads_only())
            || matches!(self, Self::History(args) if args.only_reads())
            || matches!(self, Self::Peer { command } if peer::PeerCmd::only_lists(command.as_ref()))
            || matches!(self, Self::Config { command } if command.only_reads())
    }

    /// Works on a repo whose configuration is damaged: it needs only git
    /// (`lint` not even that).
    fn git_only(&self) -> bool {
        matches!(
            self,
            Self::Lint(_)
                | Self::Draft
                | Self::Diff { .. }
                | Self::Restore { .. }
                | Self::Commit { .. }
                | Self::Pull { .. }
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Kind {
    Skill,
    Rule,
}

#[derive(Clone, Copy, ValueEnum)]
enum Switch {
    On,
    Off,
}

impl Switch {
    fn on(self) -> bool {
        matches!(self, Switch::On)
    }

    fn label(self) -> &'static str {
        if self.on() { "on" } else { "off" }
    }
}

fn main() -> Result<()> {
    match command_main() {
        Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe) => {
            Ok(())
        }
        result => result,
    }
}

fn write_output(mut output: impl Write, args: std::fmt::Arguments<'_>) {
    if let Err(e) = output.write_fmt(args)
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        panic!("failed to write CLI output: {e}");
    }
}

fn command_main() -> Result<()> {
    // An empty variable counts as unset, as it does for the daemon: clap
    // would take it as an empty value. Single-threaded here.
    for (key, value) in std::env::vars_os() {
        if value.is_empty() && key.to_str().is_some_and(|k| k.starts_with("SK1LL_")) {
            // SAFETY: no other thread runs yet.
            unsafe { std::env::remove_var(&key) };
        }
    }
    let mut cli = Cli::parse();
    if let Cmd::Completions { shell } = cli.cmd {
        let mut completion = Vec::new();
        clap_complete::generate(shell, &mut Cli::command(), "sk1ll", &mut completion);
        std::io::stdout().write_all(&completion)?;
        return Ok(());
    }
    // A relative local source means the user's cwd, which the daemon doesn't
    // share. Links and invalid sources are left for `parse_link` to handle.
    if let Cmd::Add { source, .. } = &mut cli.cmd
        && let Ok(link) = sk1ll_core::source::parse_link(source)
        && sk1ll_core::source::is_local_path(&link.source)
        && Path::new(&link.source).is_relative()
    {
        let path = std::fs::canonicalize(&link.source).or_else(|_| std::path::absolute(&link.source))?;
        *source = path.to_string_lossy().into_owned();
    }
    // Single-threaded here, before any runtime starts: the only safe place to
    // change the environment. The engine, in a daemon or in this process,
    // runs git without prompts and with the machine's credentials.
    let cfg = session::daemon_config(&cli)?;
    // SAFETY: no other thread runs yet.
    unsafe { sk1ll_daemon::prepare_process(&cfg)? };
    match cli.cmd {
        // Its stdout carries the connection, and it starts a runtime of its own.
        Cmd::Peer { command: Some(peer::PeerCmd::Serve) } => {
            return sk1ll_daemon::serve_peer(&cfg.running_peer_socket());
        }
        Cmd::Daemon => {
            sk1ll_daemon::init_logging();
            return tokio::runtime::Runtime::new()?.block_on(sk1ll_daemon::run(cfg));
        }
        _ => {}
    }
    run(cli).map_err(repair_hint)
}

/// A duplicate Item ID is repaired with `sk1ll repair-ids`: every error
/// that names one says so.
fn repair_hint(e: anyhow::Error) -> anyhow::Error {
    let msg = format!("{e:#}");
    if msg.contains("duplicate Item ID") && !msg.contains("repair-ids") {
        return anyhow::anyhow!("{msg}\nRun `sk1ll repair-ids`, then commit the repaired items");
    }
    e
}

fn run(cli: Cli) -> Result<()> {
    if matches!(cli.cmd, Cmd::Setup) {
        return setup::run(&cli);
    }
    let repo = sk1ll_daemon::locate_repo(cli.repo.as_deref(), cli.cmd.git_only())?;
    if let Cmd::Init { path } = &cli.cmd {
        let root = path.as_deref().map_or_else(|| Ok(repo.clone()), std::path::absolute)?;
        return init(&cli, &root);
    }
    let access = if cli.cmd.reads_only() { session::Access::Read } else { session::Access::Write };
    if let Cmd::Clone { url } = &cli.cmd {
        return clone(&cli, &repo, url);
    }
    // The links are the Machine's, whatever repo is selected.
    if matches!(cli.cmd, Cmd::Peer { .. }) {
        let session = Session::any(&cli, access)?;
        let Cmd::Peer { command } = cli.cmd else { unreachable!() };
        return peer::run(&session, command);
    }
    // So is the activity log, and it needs no repo at all.
    if matches!(cli.cmd, Cmd::Activity(_)) {
        let session = Session::any(&cli, access)?;
        return command(&session, cli.cmd);
    }
    let session = Session::open(&cli, &repo, access)?;
    match cli.cmd {
        Cmd::Harnesses { all, command } => harnesses::run(&session, all, command),
        cmd => command(&session, cmd),
    }
}

/// `sk1ll init`: creates the repo an engine then manages. A daemon waiting
/// for one at this path makes it; otherwise it is made here, under the
/// machine lock (it may write `machine.toml`) and the engine lock of the
/// repo the path is in (if it is in one).
fn init(cli: &Cli, root: &Path) -> Result<()> {
    sk1ll_core::git::require_git(sk1ll_core::git::MIN_VERSION)?;
    if let Some(repo) = Session::daemon_repo(cli)?
        && !session::same_path(&repo, root)
    {
        bail!(
            "the sk1ll daemon manages {} on this Machine, and one engine manages a Machine at a time; stop the \
             daemon to create a repo at {}, or select {} to work there",
            repo.display(),
            root.display(),
            repo.display()
        );
    }
    if let Some(session) = Session::daemon_for(cli, root)?
        && !session.status.repo_ready
    {
        // The daemon's Init ends first-run setup; it can't see this shell's
        // environment, so the config directories it points at are added
        // first: on a Machine without the machine.toml it manages, as below.
        let config = session.block(session.client.call::<ep::MachineConfigPath>((), &()))?;
        if std::fs::symlink_metadata(&config).is_err() {
            harnesses::adopt_candidates(&session)?;
        }
        session.block(session.client.init())?;
    } else if let Some(session) = Session::daemon_for(cli, root)? {
        // The daemon manages this repo, which exists already.
        drop(session);
        bail!("{} is already a skills repo", root.display());
    } else {
        let cfg = session::daemon_config(cli)?;
        // A machine without machine.toml is set up for the first time here,
        // by an engine in this process (which holds the machine lock).
        let machine_path = cfg.machine_config.clone();
        let first_run = !root.join(".git").exists() && std::fs::symlink_metadata(&machine_path).is_err();
        let engine = first_run.then(|| Session::for_new_repo(cli, root)).transpose()?;
        let _machine = match engine {
            Some(_) => None,
            None => Some(sk1ll_daemon::MachineLock::acquire(&cfg)?),
        };
        let _lock = sk1ll_core::EngineLock::for_new_repo(root)?;
        // Checked again now that the engine holds the machine lock: another sk1ll may have set this
        // Machine up (or created the repo) since the first look, and then this is no first run.
        let first_run = first_run && !root.join(".git").exists() && std::fs::symlink_metadata(&machine_path).is_err();
        if let Some(session) = engine.as_ref().filter(|_| first_run) {
            // The config directories this environment points at, added as
            // first-run setup adds them; then the opt-in presets it finds
            // (see MachineConfig::adopt_detected_presets), as Init does.
            if !session.status.repo_ready && session::same_path(&session.status.repo, root) {
                harnesses::adopt_candidates(session)?;
            }
            for warning in MachineConfig::adopt_detected_presets(&machine_path, root)? {
                eprintln!("{warning}");
            }
        }
        std::fs::create_dir_all(root)?;
        Repo::init_committed(root)?;
    }
    println!("initialized skills repo at {}", root.display());
    println!("To let agents add skills: sk1ll add https://github.com/0xV1p3r/0xSk1ll/tree/main/skills/sk1ll");
    Ok(())
}

/// `sk1ll clone`: the engine takes the repo from a Git remote. Nothing goes
/// into a Harness until the user confirms which ones.
fn clone(cli: &Cli, root: &Path, url: &str) -> Result<()> {
    let session = match Session::daemon_repo(cli)? {
        Some(_) => Session::any(cli, session::Access::Write)?,
        None => Session::for_new_repo(cli, root)?,
    };
    if session.status.repo_ready {
        bail!("{} is already a skills repo; `sk1ll backup set <url>` gives it a backup", session.status.repo.display());
    }
    let url = local_path(url)?;
    take_repo(&session, &url)?;
    let status = session.block(session.client.status())?;
    println!("cloned the skills repo into {}", status.repo.display());
    if status.review_harnesses {
        println!("{REVIEW}");
    }
    Ok(())
}

/// Clones `url`, after adding the config directories this environment
/// points at on a Machine set up for the first time.
fn take_repo(s: &Session, url: &str) -> Result<()> {
    // `local_path` made one that exists absolute.
    if sk1ll_core::source::without_cwd(url).is_none() {
        bail!("there is no `{}` here; give a Git URL or the path of a repo", terminal_text(url));
    }
    let config = s.block(s.client.call::<ep::MachineConfigPath>((), &()))?;
    if std::fs::symlink_metadata(&config).is_err() {
        harnesses::adopt_candidates(s)?;
    }
    s.block(s.client.call::<ep::Clone>((), &CloneRequest { url: url.into() })).map_err(fetch_hint)
}

/// A relative local path means the user's cwd, which the daemon doesn't share.
fn local_path(url: &str) -> Result<String> {
    let path = Path::new(url);
    Ok(if path.is_relative() && path.exists() {
        std::fs::canonicalize(path)?.to_string_lossy().into_owned()
    } else {
        url.to_string()
    })
}

/// Every Skill, then every Rule, of the repo.
fn list_repo(s: &Session) -> Result<()> {
    let repo = s.block(s.client.repo(false))?;
    // A new item gets its Item ID from the next change the engine
    // makes (the daemon's reconcile, a sync), except into a pending pull.
    let unassigned =
        repo.skills.iter().filter(|s| s.id.is_none()).count() + repo.rules.iter().filter(|r| r.id.is_none()).count();
    for skill in repo.skills {
        let origin = match skill.origin {
            Origin::Personal if skill.shadows_import => "personal*",
            Origin::Personal => "personal",
            Origin::Imported => "imported",
        };
        let line = format!(
            "{:<24} {:<10} {}",
            terminal_text(&skill.name),
            origin,
            terminal_text(skill.description.as_deref().unwrap_or_default())
        );
        println!("{}", line.trim_end());
    }
    for rule in repo.rules {
        let scope = rule.harnesses.map(|t| format!("[{}] ", terminal_text(&t.join(", ")))).unwrap_or_default();
        let line = format!(
            "{:<24} {:<10} {scope}{}",
            terminal_text(&rule.name),
            "rule",
            terminal_text(rule.description.as_deref().unwrap_or_default())
        );
        println!("{}", line.trim_end());
    }
    if unassigned > 0 && repo.pull_pending {
        println!(
            "{} no Item ID until the pending pull finishes, so no Assignment toggle; run `sk1ll pull`",
            plural(unassigned, "item has", "items have")
        );
    }
    Ok(())
}

/// What a Machine with a repo from elsewhere has to do first.
const REVIEW: &str = "nothing goes into your harnesses yet: look at them with `sk1ll harnesses`, then run `sk1ll \
                      harnesses confirm` (or go through both with `sk1ll setup`)";

/// Every other command, as a request to the engine.
fn command(s: &Session, cmd: Cmd) -> Result<()> {
    let c = &s.client;
    match cmd {
        Cmd::Lint(args) => lint::run(s, args)?,
        Cmd::Explain(args) => explain::run(s, args)?,
        Cmd::Search(args) => search::run(s, args)?,
        Cmd::Tag(args) => tag::run(s, args)?,
        Cmd::Collection { command } => collection::run(s, command)?,
        Cmd::Favorite(args) => library::favorite(s, args)?,
        Cmd::Pin(args) => library::pin(s, args)?,
        Cmd::Searches(args) => library::searches(s, args)?,
        Cmd::Relations(args) => relations::run(s, args)?,
        Cmd::Requires(args) => relations::declare(s, RelationKind::Requires, args)?,
        Cmd::Recommends(args) => relations::declare(s, RelationKind::Recommends, args)?,
        Cmd::History(args) => history::run(s, args)?,
        Cmd::Activity(args) => activity::run(s, args)?,
        Cmd::Assignments { command } => assignment_history::run(s, command)?,
        Cmd::Config { command } => portable::run(s, command)?,
        Cmd::Conflicts => {
            // Their ids and names are what the next command acts on.
            let conflicts = s.block(c.call::<ep::Conflicts>(Fresh { fresh: true }, &()))?;
            let skills = unmanaged_skills_for_hints(s, &conflicts);
            for e in &conflicts {
                let kind = e.conflict_kind.map_or("instructions", ConflictKind::as_str);
                let qualified = ambiguous_conflict(&conflicts, e, skills.as_deref());
                let reason = conflict_reason(&e.harness, kind, &e.name, e.reason.as_deref(), qualified);
                println!("! {:<10} {} {}{reason}", e.harness, e.name, e.dest.display());
            }
            // The recovery entries that hold a change need a decision too.
            for e in s.block(c.recovered())?.into_iter().filter(|e| e.recovered_state().is_some_and(State::needs_user))
            {
                print_recovered(&e, false);
            }
        }
        Cmd::Recover { command: RecoverCmd::List(args) } if args.plain() => {
            for e in s.block(c.call::<ep::Recovered>(Fresh { fresh: true }, &()))? {
                print_recovered(&e, args.paths);
            }
        }
        Cmd::Recover { command: RecoverCmd::List(args) } => recover::list(s, args)?,
        Cmd::Recover { command: RecoverCmd::Adopt(args) } => match args.single() {
            Some(id) => println!("adopted into {}", s.block(c.call::<ep::AdoptDisplaced>(id, &()))?.display()),
            None => recover::adopt(s, args)?,
        },
        Cmd::Recover { command: RecoverCmd::Export(args) } => recover::export(s, args)?,
        Cmd::Recover { command: RecoverCmd::Discard(args) } if !args.everything() => match args.single() {
            Some(id) => s.block(c.call::<ep::DiscardDisplaced>(id, &()))?,
            None => recover::discard(s, args)?,
        },
        Cmd::Recover { command: RecoverCmd::Discard(recover::DiscardArgs { yes, .. }) } => {
            let entries = s.block(c.call::<ep::Recovered>(Fresh { fresh: true }, &()))?;
            if entries.is_empty() {
                println!("nothing in recovery");
                return Ok(());
            }
            if !yes && !std::io::stdin().is_terminal() {
                bail!("discarding everything in recovery requires terminal confirmation or `--yes`");
            }
            for e in &entries {
                print_recovered(e, false);
            }
            let count = plural(entries.len(), "entry", "entries");
            if !yes && !confirm(&format!("delete {count} for good?"))? {
                bail!("aborted");
            }
            // What was listed is what goes: not an entry set aside since.
            let ids: Vec<_> = entries.into_iter().filter_map(|e| e.id).collect();
            let listed = ids.len();
            let left = s
                .block(c.call::<ep::DiscardRecovered>((), &sk1ll_daemon::local_api::DiscardRecoveredRequest { ids }))?
                .left;
            println!("discarded {}", plural(listed - left.len(), "entry", "entries"));
            if !left.is_empty() {
                let why: Vec<_> = left.iter().map(|l| format!("  {}: {}", l.id, l.error)).collect();
                bail!("left {} in recovery:\n{}", plural(left.len(), "entry", "entries"), why.join("\n"));
            }
        }
        Cmd::Recover { command: RecoverCmd::DismissNotes } => match s.block(c.call::<ep::DismissKeepNotes>((), &()))? {
            0 => println!("no notes to dismiss"),
            n => println!("dismissed {}; `sk1ll status` shows what is left", plural(n, "note", "notes")),
        },
        Cmd::List(args) if args.unmanaged => {
            for skill in
                s.block(c.call::<ep::Skills>((), &()))?.into_iter().filter(|e| e.kind == ContentType::Unmanaged)
            {
                let harnesses: std::collections::BTreeSet<_> =
                    skill.variants.iter().flat_map(|v| v.locations.iter().map(|l| l.harness.as_str())).collect();
                println!(
                    "{:<24} {:<24} {}",
                    terminal_text(&skill.name),
                    terminal_text(&harnesses.into_iter().collect::<Vec<_>>().join(", ")),
                    if skill.variants.len() > 1 { "differs" } else { "" }
                );
            }
        }
        Cmd::List(args) => library::list(s, args)?,
        Cmd::Edit { name } => {
            let path = s.block(c.call::<ep::Editable>(&ItemQuery { item: name.to_string() }, &()))?;
            open_editor(&path)?;
        }
        Cmd::Add { source, path, git_ref, list: true, .. } => {
            let request = ResolveImportRequest {
                link: source,
                path: path.unwrap_or_default(),
                git_ref: git_ref.unwrap_or_default(),
            };
            let r = s.block(c.call::<ep::ResolveImport>((), &request)).map_err(fetch_hint)?;
            println!("{} @ {} ({})", terminal_text(&r.source), terminal_text(&r.git_ref), short(&r.commit));
            if r.candidates.is_empty() {
                println!("no SKILL.md found");
            }
            for candidate in &r.candidates {
                let path = terminal_text(if candidate.path.is_empty() { "." } else { &candidate.path });
                let taken = if candidate.taken { "taken" } else { "" };
                let description = terminal_text(candidate.description.as_deref().unwrap_or_default());
                println!("{path:<32} {:<24} {taken:<5} {description}", terminal_text(&candidate.default_name));
                println!("  {} bytes total", candidate.total_bytes);
                for warning in &candidate.warnings {
                    let kinds: Vec<_> = warning.kinds.iter().map(|kind| kind.label()).collect();
                    println!("  \"{}\": {}", terminal_text(&warning.path), kinds.join(", "));
                }
            }
            related::list(s, &r);
        }
        Cmd::Add { source, path, git_ref, name, with, require, .. } if !with.is_empty() => {
            let request = AddImportRequest { name: name.unwrap_or_default(), source, path, git_ref, commit: None };
            related::add_with(s, request, &with, require)?;
        }
        Cmd::Add { source, path, git_ref, name, .. } => {
            // An empty name is the skill's default name, decided by the engine.
            let narrowed = path.is_some() || git_ref.is_some();
            let req = AddImportRequest { name: name.clone().unwrap_or_default(), source, path, git_ref, commit: None };
            match s.block(c.call::<ep::AddImport>((), &req)).map_err(fetch_hint) {
                Ok(r) => {
                    println!("added {} @ {}", r.name, short(&r.new_commit));
                    related::after_add(s, &r.name)?;
                }
                Err(e) => {
                    let (bundled, e) = bundled_fallback(&req.source, narrowed, e)
                        .map_err(|e| anyhow::anyhow!("{}", terminal_text(&e.to_string())))?;
                    let name = name.unwrap_or_else(|| bundled.to_string());
                    let create = CreateItemRequest {
                        kind: "skill".into(),
                        name: name.clone(),
                        description: None,
                        bundled: Some(bundled.into()),
                    };
                    s.block(c.call::<ep::CreateItem>((), &create))?;
                    print_bundled(&e, &name);
                }
            }
        }
        Cmd::Update { name: Some(name), dry_run: true, .. } => {
            print_import_changes(
                &name,
                s.block(c.call::<ep::ImportChanges>((&name, &ImportChangesQuery { upstream: None }), &()))
                    .map_err(|e| anyhow::anyhow!("{}", terminal_text(&e.to_string())))?,
            );
        }
        Cmd::Update { name, force, .. } => {
            let updated = s.block(c.update_imports(&UpdateImportsRequest { name, force, expected: None }))?;
            let ImportsUpdated { updated, failed } = updated;
            if updated.is_empty() && failed.is_empty() {
                println!("no imports to update; import a skill with `sk1ll add <link>`");
            }
            for r in &updated {
                print_update(&r.name, r.old_commit.as_deref(), &r.new_commit, r.changed);
            }
            let changed: Vec<_> = updated.iter().filter(|r| r.changed).map(|r| session::shell_arg(&r.name)).collect();
            match &changed[..] {
                [] => {}
                [name] => println!("review with `sk1ll diff {name}`, then `sk1ll commit {name}`"),
                names => println!("review each with `sk1ll diff <name>`, then `sk1ll commit {}`", names.join(" ")),
            }
            related::after_update(s, &updated);
            for import in &failed {
                eprintln!("{}: {}", terminal_text(&import.name), terminal_text(&import.message));
            }
            if !failed.is_empty() {
                bail!("Could not update {}", plural(failed.len(), "import", "imports"));
            }
        }
        Cmd::Remove { name, force, yes } => {
            // A personal skill of its name hides an import: nothing changes for the others.
            let used = |skill: &sk1ll_core::Skill| skill.name == name && skill.origin == Origin::Imported;
            if s.block(c.repo(false))?.skills.iter().any(used) {
                let item = sk1ll_core::ItemRef::Skill(name.clone());
                relations::confirm_impact(s, &PlannedChange::DeleteItem { item }, yes)?;
            }
            if let Err(e) = s.block(c.call::<ep::RemoveImport>((), &RemoveImportRequest { name: name.clone(), force }))
            {
                let message = e.to_string();
                if message != format!("no import named `{name}`") && !message.starts_with("invalid skill name") {
                    return Err(e);
                }
                // A personal item has a name too, but nothing upstream to remove it from: it is deleted.
                let named = |kind: Kind| personal_item(s, &format!("{}:{name}", kind.label())).ok();
                let found: Vec<_> = match personal_item(s, &name) {
                    Ok(item) => vec![item],
                    Err(_) => [Kind::Skill, Kind::Rule].into_iter().filter_map(named).collect(),
                };
                if found.is_empty() {
                    return Err(e);
                }
                let what: Vec<_> = found.iter().map(|(kind, _)| kind.label()).collect();
                let commands: Vec<_> =
                    found.iter().map(|(kind, name)| format!("`sk1ll delete {}`", item_arg(*kind, name))).collect();
                bail!(
                    "`{}` is a personal {}, not an import; delete it with {}",
                    found[0].1,
                    what.join(" and a personal "),
                    commands.join(" or ")
                );
            }
            println!("removed {name}");
        }
        Cmd::New { kind, name, description } => {
            let request =
                CreateItemRequest { kind: kind.label().into(), name: name.clone(), description, bundled: None };
            s.block(c.call::<ep::CreateItem>((), &request))?;
            let item = item_arg(kind, &name);
            let path = s.block(c.call::<ep::Editable>(&ItemQuery { item: item.to_string() }, &()))?;
            println!("created the personal {} {name} at {}", kind.label(), path.display());
            // The bare name, unless a skill and a rule share it.
            let edit = if personal_item(s, &name).is_ok() { session::shell_arg(&name) } else { item };
            println!("write it with `sk1ll edit {edit}`");
        }
        Cmd::Delete { item, yes } => {
            let (kind, name) = personal_item(s, &item)?;
            let item_ref = match kind {
                Kind::Skill => sk1ll_core::ItemRef::Skill(name.clone()),
                Kind::Rule => sk1ll_core::ItemRef::Rule(name.clone()),
            };
            if !yes && !std::io::stdin().is_terminal() {
                bail!("deleting a {} requires terminal confirmation or `--yes`", kind.label());
            }
            relations::show_impact(s, &PlannedChange::DeleteItem { item: item_ref.clone() })?;
            let drafted = s.block(c.draft_fresh())?.iter().find(|d| d.item == item_ref).map(|d| d.change);
            let never_committed = drafted == Some(ChangeKind::Added);
            let consequence = match drafted {
                Some(ChangeKind::Added) => "It has never been committed. Its files move to the recovery area.",
                Some(_) => "Its uncommitted changes move to the recovery area. The committed version can be restored.",
                None => "The committed version can be restored.",
            };
            if !yes
                && !confirm(&format!("Delete the personal {} {}? {consequence}", kind.label(), terminal_text(&name)))?
            {
                bail!("aborted");
            }
            s.block(
                c.call::<ep::DeleteItem>((), &DeleteItemRequest { kind: kind.label().into(), name: name.clone() }),
            )?;
            println!("deleted {} {} in the draft", kind.label(), terminal_text(&name));
            if drafted.is_some() {
                println!("what wasn't committed is in the recovery area; see `sk1ll recover list`");
            }
            if never_committed {
                println!("This item has never been committed. There is no committed version to restore.");
            } else {
                let arg = item_arg(kind, &name);
                let item = terminal_text(&arg);
                println!(
                    "commit the deletion with `sk1ll commit {item}`, or recover the committed version with `sk1ll restore {item}`"
                );
            }
        }
        Cmd::Rename { item, to } => {
            let (kind, name) = personal_item(s, &item)?;
            let request = RenameItemRequest { kind: kind.label().into(), name: name.clone(), to: to.clone() };
            let renamed = s.block(c.call::<ep::RenameItem>((), &request))?.item;
            println!("renamed {} {name} to {to} in the draft; its Item ID and Assignment go with it", kind.label());
            println!("commit the rename with `sk1ll commit {} {}`", item_arg(kind, &name), renamed);
        }
        Cmd::Fork { name } => {
            s.block(c.call::<ep::Fork>((), &ImportName { name: name.to_string() }))?;
            println!("moved {name} to personal/");
        }
        Cmd::Status => {
            let repo = s.block(c.repo(false))?;
            print_machine_state(s)?;
            if repo.pull_pending {
                println!("pull pending. Run `sk1ll pull` to finish");
                return Ok(());
            }
            if let Some(line) = release_check::notice() {
                println!("{line}");
            }
            for import in &repo.imports {
                let state = match import.state {
                    ImportState::Clean => "clean",
                    ImportState::Modified if import.commit.is_none() => "unverified (no entry in sk1ll.lock)",
                    ImportState::Modified => "modified locally",
                    ImportState::Missing => "not vendored (run `sk1ll update`)",
                };
                println!("import {:<24} {}", import.name, state);
            }
            // Changed entries are what the user still has to adopt or discard,
            // but for the edits they chose to overwrite, which only wait there.
            let recovered = s.block(c.call::<ep::Recovered>(Fresh { fresh: true }, &()))?;
            let kept = recovered.iter().filter(|e| e.recovered_state().is_some_and(State::needs_user)).count();
            if kept > 0 {
                println!(
                    "recovery: {} to adopt or discard; review with `sk1ll recover list`",
                    plural(kept, "changed entry", "changed entries")
                );
            }
            let overwritten = recovered.iter().filter(|e| e.recovered_state() == Some(State::Overwritten)).count();
            if overwritten > 0 {
                println!(
                    "recovery: {} you overwrote or restored kept; adopt or discard with `sk1ll recover`",
                    plural(overwritten, "edit", "edits")
                );
            }
            // Blocked, Behind or a Conflict: placing nothing doesn't make the Machine in sync.
            let settled = kept == 0 && s.status.headline >= sk1ll_proto::MachineStatus::Drafting;
            let actions =
                s.block(c.call::<ep::PreviewSync>(SyncPreviewQuery::default(), &()))?.actions.unwrap_or_default();
            print_plan(s, &actions, if settled { "harnesses in sync" } else { "nothing to place in the harnesses" });
        }
        Cmd::Sync { dry_run: true, force } => {
            let preview = s.block(c.sync(&SyncRequest { dry_run: true, force, ..Default::default() }))?;
            print_plan(s, &preview.actions.unwrap_or_default(), "harnesses in sync");
        }
        Cmd::Sync { dry_run: false, force } => {
            let result = s.block(c.sync(&SyncRequest { force, ..Default::default() }))?;
            let (kept, conflicts) = (&result.kept, &result.conflicts);
            if conflicts.is_empty() && result.errors.is_empty() {
                println!("harnesses in sync");
            }
            let skills = unmanaged_skills_for_hints(s, conflicts);
            let mut adopts = Vec::new();
            for x in conflicts {
                let kind = x.conflict_kind.map_or("instructions", ConflictKind::as_str);
                let qualified = ambiguous_conflict(conflicts, x, skills.as_deref());
                let reason = conflict_reason(&x.harness, kind, &x.name, x.reason.as_deref(), qualified);
                adopts.extend(adopt_command(&x.harness, kind, &x.name, x.reason.as_deref(), qualified));
                let name = if kind == "instructions" { names_only(&x.items) } else { x.name.clone() };
                println!("! {:<10} {}{reason}", x.harness, placement_what(kind, &name, &x.dest));
            }
            for x in kept {
                println!(
                    "kept in recovery as {}: the edit to {} (`sk1ll recover adopt` or `sk1ll recover discard` it)",
                    x.id.as_deref().unwrap_or_default(),
                    x.dest.display()
                );
            }
            for error in &result.errors {
                eprintln!("error: {error}");
            }
            if !result.errors.is_empty() {
                bail!("{} failed", plural(result.errors.len(), "action", "actions"));
            }
            match (&conflicts[..], &adopts[..]) {
                ([], _) => {}
                ([_], [adopt]) => bail!(
                    "1 conflict left alone: `{adopt}` the edit into the repo, or `sk1ll sync --force` to overwrite it \
                     (it is kept in recovery)"
                ),
                (conflicts, _) => bail!(
                    "{} left alone: resolve each as its line above says, or `sk1ll sync --force` to overwrite the \
                     edits (each is kept in recovery)",
                    plural(conflicts.len(), "conflict", "conflicts")
                ),
            }
        }
        Cmd::Render { harness } => {
            let files = s.block(c.call::<ep::RenderInstructions>(&harness, &()))?;
            if files.is_empty() {
                eprintln!("no instructions selected for `{harness}`");
            }
            for f in files {
                println!("==> {} <==\n{}\n", f.path.display(), f.content.trim_end());
            }
        }
        Cmd::Draft => {
            let draft = s.block(c.draft())?;
            if draft.is_empty() {
                println!("no Draft: everything is committed");
            }
            for d in draft {
                println!("{} {}", change_sym(d.change), d.item);
            }
        }
        Cmd::Diff { item } => {
            print!("{}", s.block(c.call::<ep::Diff>(&ItemQuery { item: item.to_string() }, &()))?.diff)
        }
        Cmd::Commit { items, all, message, author, push } => {
            let items = match (items.is_empty(), all) {
                (false, _) => items,
                (true, true) => {
                    let draft = s.block(c.draft_fresh())?;
                    if draft.is_empty() {
                        println!("no Draft to commit: everything is committed");
                        return Ok(());
                    }
                    draft.iter().map(|d| d.item.to_string()).collect()
                }
                (true, false) => bail!(
                    "name the draft items to commit (`sk1ll draft` lists them), or commit every one with `sk1ll \
                     commit --all`"
                ),
            };
            let resp = s.block(c.call::<ep::Commit>((), &CommitRequest { items, message, author, reviewed: None }))?;
            println!("committed {} as {}", names(&resp.items), short(&resp.sha));
            if push {
                s.block(c.push())?;
                println!("pushed to the backup");
            } else if let Some(backup) = &s.status.backup {
                if backup.authorization_required {
                    println!("backup needs authorization. Retry with `sk1ll push`");
                } else if backup.on_commit {
                    match s.block(c.push()) {
                        Ok(_) => println!("pushed to the backup"),
                        Err(e) => eprintln!("committed locally, but the backup failed: {e}"),
                    }
                } else {
                    match backup.automatic && !s.in_process() {
                        true => println!("the daemon pushes it to the backup"),
                        false => println!("run `sk1ll push` to push it to the backup"),
                    }
                }
            }
        }
        Cmd::RepairIds => match s.block(c.call::<ep::RepairIds>((), &()))? {
            0 => println!("every item has an Item ID of its own; nothing to repair"),
            n => println!(
                "gave {} a fresh Item ID of its own in the Draft; commit {}",
                plural(n, "item", "items"),
                if n == 1 { "it" } else { "them" }
            ),
        },
        Cmd::Push => match s.block(c.push())?.pushed {
            true => println!("pushed to the backup"),
            false => println!("nothing to push"),
        },
        Cmd::Restore { items, all, yes } => {
            let reviewed = if all {
                // What is confirmed is what gets restored: as of now.
                let draft = s.block(c.draft_fresh())?;
                if draft.is_empty() {
                    println!("no draft to restore");
                    return Ok(());
                }
                for d in &draft {
                    println!("{} {}", change_sym(d.change), d.item);
                }
                let question = match draft.len() {
                    1 => "discard the draft item?".to_string(),
                    n => format!("discard all {n} draft items?"),
                };
                if !yes && !confirm(&question)? {
                    bail!("aborted");
                }
                Some(
                    draft.into_iter().map(|d| ReviewedDraftItem { item: d.item, fingerprint: d.fingerprint }).collect(),
                )
            } else {
                None
            };
            let listed: Vec<_> = reviewed.iter().flatten().map(|d: &ReviewedDraftItem| d.item.clone()).collect();
            let resp = s.block(c.call::<ep::Restore>((), &RestoreRequest { items, all, reviewed }))?;
            // A Git repository of its own, or a manifest the baseline doesn't have, stays.
            let left: Vec<_> = listed.into_iter().filter(|item| !resp.discarded.contains(item)).collect();
            if all && left.is_empty() {
                println!("Draft restored to the last commit");
            } else if all {
                if !resp.discarded.is_empty() {
                    println!("restored {}", names(&resp.discarded));
                }
                println!("left in the draft: {}; `sk1ll restore <item>` says why", names(&left));
            } else if resp.discarded.is_empty() {
                println!("nothing was restored");
            } else {
                println!("restored {}", names(&resp.discarded));
            }
            if !resp.kept.is_empty() {
                println!("kept your version of what the pull is blocked on in recovery: {}", resp.kept.join(" "));
                println!(
                    "run `sk1ll pull` to take the newer commits; `sk1ll recover adopt <id>` brings yours back after"
                );
            }
            if !resp.overwritten.is_empty() {
                println!("kept what you discarded in recovery: {}", resp.overwritten.join(" "));
                println!(
                    "`sk1ll recover adopt <id>` brings a file back; `sk1ll recover discard <id>` deletes it for good"
                );
            }
        }
        Cmd::Pull { keep, keep_all } => {
            let pulled = match (keep_all, keep.is_empty()) {
                (false, true) => s.block(c.pull()).map(|result| (result, Vec::new())),
                _ => s
                    .block(c.call::<ep::PullKeep>((), &PullKeepRequest { items: keep, all: keep_all }))
                    .map(|r| (r.pull, r.kept)),
            };
            // What an interrupted keep left in recovery, whether the pull went
            // through or not; not being able to read it hides nothing else.
            if let Ok(status) = s.block(c.status()) {
                print_keep_report(&status.keep_report);
            }
            let (result, kept) = pulled?;
            match result {
                PullResult::UpToDate => println!("already on the latest commit"),
                PullResult::Updated { from, to } => {
                    println!("moved from commit {} to {}", from.as_deref().map_or("(none)", short), short(&to));
                }
                PullResult::Blocked { baseline, items, pending: true } => bail!(
                    "pull pending at {}: {} changed while it was updating them. Keep your version with `sk1ll pull \
                     --keep {}`, or take theirs with `sk1ll restore {}` and then `sk1ll pull`",
                    short(&baseline),
                    names(&items),
                    spaced(&items),
                    spaced(&items)
                ),
                PullResult::Blocked { items, pending: false, .. } => {
                    bail!("blocked: {}", sk1ll_daemon::local_api::blocked_hint(&items))
                }
                PullResult::Diverged { .. } => bail!(
                    "this Machine and the backup each have commits the other lacks; nothing was changed. Integrate \
                     them with `sk1ll resolve backup`"
                ),
            }
            if !kept.is_empty() {
                println!(
                    "kept your version of {} on top, as Draft: it replaces the other change to {}",
                    names(&kept),
                    if kept.len() == 1 { "it" } else { "them" }
                );
                println!("review with `sk1ll diff {}`, then `sk1ll commit {}`", spaced(&kept), spaced(&kept));
            }
        }
        Cmd::Adopt { harness, name } => {
            require_harness(s, &harness)?;
            let target = adopt_target(s, harness, &name)?;
            s.block(c.call::<ep::Adopt>((), &target))?;
            let item = session::shell_arg(&format!("{}:{}", target.kind.as_str(), target.name));
            println!("adopted {} from {} into the draft; review with `sk1ll diff {item}`", target.name, target.harness);
        }
        Cmd::Backup { command } => backup::run(
            s,
            match command {
                Some(backup::BackupCmd::Set { url }) => Some(backup::BackupCmd::Set { url: local_path(&url)? }),
                command => command,
            },
        )?,
        Cmd::Resolve(args) => resolve::run(s, args)?,
        Cmd::Assign { harness, copy_from: Some(source), from, machine, .. } => {
            assign::copy(s, machine.as_deref(), from.as_deref(), &source, &harness)?;
        }
        Cmd::Assign { harness, kind, name, state, default_skills, default_rules, all, machine, yes, .. } => {
            let change = assign::Change { kind, name, state, default_skills, default_rules, all, yes };
            assign::assign(s, machine.as_deref(), &harness, change)?;
        }
        Cmd::Init { .. }
        | Cmd::Harnesses { .. }
        | Cmd::Clone { .. }
        | Cmd::Peer { .. }
        | Cmd::Setup
        | Cmd::Daemon
        | Cmd::Completions { .. } => unreachable!(),
    }
    Ok(())
}

/// Opens `path` in the user's editor and waits for it.
fn open_editor(path: &Path) -> Result<()> {
    let editor = std::env::var("VISUAL")
        .ok()
        .filter(|e| !e.trim().is_empty())
        .or_else(|| std::env::var("EDITOR").ok().filter(|e| !e.trim().is_empty()))
        .context("set $VISUAL or $EDITOR to edit a Skill or Rule")?;
    let status =
        std::process::Command::new("sh").args(["-c", &format!("{editor} \"$1\""), "sk1ll-edit"]).arg(path).status()?;
    if !status.success() {
        bail!("editor exited with {status}");
    }
    Ok(())
}

/// `skill:<name>` or `rule:<name>`, quoted for a shell where it needs it.
fn item_arg(kind: Kind, name: &str) -> String {
    session::shell_arg(&format!("{}:{name}", kind.label()))
}

/// Resolves a bare name against the current Harness conflicts and unmanaged skills.
fn adopt_target(s: &Session, harness: String, input: &str) -> Result<ConflictTarget> {
    let (kind, name) = match input.split_once(':') {
        Some(("skill", name)) => (ConflictKind::Skill, name),
        Some(("rule", name)) => (ConflictKind::Rule, name),
        _ => {
            let conflicts = s.block(s.client.call::<ep::Conflicts>(Fresh { fresh: true }, &()))?;
            let same = |kind| {
                conflicts.iter().any(|e| e.harness == harness && e.name == input && e.conflict_kind == Some(kind))
            };
            let rule = same(ConflictKind::Rule);
            let block = same(ConflictKind::Instructions);
            let skill = same(ConflictKind::Skill)
                || (rule || block) && unmanaged_at(&s.block(s.client.call::<ep::Skills>((), &()))?, &harness, input);
            let kind = match (rule, skill, block) {
                (true, true, _) => bail!(
                    "both a skill and a rule are named `{input}` in `{harness}`; say `skill:{input}` or `rule:{input}`"
                ),
                (true, false, _) => ConflictKind::Rule,
                (false, false, true) => ConflictKind::Instructions,
                // Includes retried adoptions, which need not have a Conflict.
                _ => ConflictKind::Skill,
            };
            (kind, input)
        }
    };
    Ok(ConflictTarget { harness, name: name.into(), kind })
}

/// The personal skill or rule `item` names: a bare name, `skill:<name>` or
/// `rule:<name>`. An Import, or a name both a skill and a rule have, says
/// what to run instead.
fn personal_item(s: &Session, item: &str) -> Result<(Kind, String)> {
    let (kinds, name) = match item.split_once(':') {
        Some(("skill", name)) => (&[Kind::Skill][..], name),
        Some(("rule", name)) => (&[Kind::Rule][..], name),
        _ => (&[Kind::Skill, Kind::Rule][..], item),
    };
    let repo = s.block(s.client.repo(false))?;
    let skill = repo.skills.iter().find(|skill| skill.name == name);
    let found: Vec<Kind> = kinds
        .iter()
        .copied()
        .filter(|kind| match kind {
            Kind::Skill => skill.is_some_and(|skill| skill.origin == Origin::Personal),
            Kind::Rule => repo.rules.iter().any(|rule| rule.name == name),
        })
        .collect();
    match found[..] {
        [kind] => Ok((kind, name.to_string())),
        [_, _] => bail!("both a skill and a rule are named `{name}`; say `skill:{name}` or `rule:{name}`"),
        _ if kinds.contains(&Kind::Skill) && skill.is_some_and(|skill| skill.origin == Origin::Imported) => bail!(
            "`{name}` is an import; remove it with `sk1ll remove {0}`, or make it a personal skill with `sk1ll fork {0}`",
            session::shell_arg(name)
        ),
        _ => bail!("no personal skill or rule named `{name}` (see `sk1ll list`)"),
    }
}

fn require_harness(s: &Session, harness: &str) -> Result<()> {
    if !s.block(s.client.harnesses())?.iter().any(|h| h.name == harness) {
        bail!("unknown harness `{harness}` on this machine (see `sk1ll harnesses`)");
    }
    Ok(())
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Skill => "skill",
            Self::Rule => "rule",
        }
    }
}

/// What stands between this Machine and the others, as `status` says it
/// before the sync plan: the harness review, Blocked (and on what),
/// histories that went apart, the backup and the linked Machines.
fn print_machine_state(s: &Session) -> Result<()> {
    let status = &s.status;
    let report = &status.report;
    if status.review_harnesses {
        println!("{REVIEW}");
    }
    if report.blocked {
        let commit = status.stopped.as_ref().map_or("the new one", |stopped| short(&stopped.commit));
        println!("blocked: the update to {commit} is pending; {}", report_hint(&report.clashes));
    }
    for divergence in &status.divergences {
        println!(
            "{} and this Machine each have commits the other lacks; merge them with `sk1ll resolve {}`",
            terminal_text(&divergence.name),
            resolve::argument(divergence)
        );
    }
    if let Some(line) = status.backup.as_ref().and_then(backup::status_line) {
        println!("{line}");
    }
    if let Some(reason) = &report.push_refused {
        println!("push refused by the backup: {}", terminal_text(reason.trim()));
        println!("pushing again won't help: fix what it names and commit the fix");
    }
    let peers = s.block(s.client.call::<ep::Peers>((), &()))?;
    for request in &peers.requests {
        println!("{} asks to be linked; see `sk1ll peer`", terminal_text(&request.machine.name));
    }
    for peer in &peers.peers {
        println!("linked: {:<18} {}", terminal_text(&peer.name), peer::describe(peer));
    }
    print_keep_report(&status.keep_report);
    if let Some(error) = &status.last_error {
        println!("last error: {error}");
    }
    Ok(())
}

/// Orders two `major.minor.patch[-pre]` releases; a pre-release comes
/// before its release. `None`: one of them isn't a release number.
fn release_order(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    fn parse(v: &str) -> Option<([u64; 3], Option<&str>)> {
        let v = v.split_whitespace().next()?;
        let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
        let mut parts = core.split('.').map(|p| p.parse().ok());
        let numbers = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some((numbers, pre))
    }
    let ((a, a_pre), (b, b_pre)) = (parse(a)?, parse(b)?);
    Some(a.cmp(&b).then_with(|| match (a_pre, b_pre) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(x), Some(y)) => {
            // Dot-separated identifiers; numbers compare as numbers (`rc.9` < `rc.10`).
            let id = |p: &str| p.parse::<u64>().map_or((1, 0, p.to_string()), |n| (0, n, String::new()));
            x.split('.').map(id).cmp(y.split('.').map(id))
        }
    }))
}

/// What interrupted keeps left in recovery, each with the command that
/// brings it back.
fn print_keep_report(report: &[sk1ll_core::draft::Unkept]) {
    if report.is_empty() {
        return;
    }
    println!("an interrupted keep left your versions in recovery:");
    for u in report {
        match &u.entry {
            Some(id) => println!("  {} ({}): bring it back with `sk1ll recover adopt {id}`", u.item, u.error),
            None => println!("  {} ({})", u.item, u.error),
        }
    }
    if report.iter().any(|u| u.entry.is_none()) {
        println!("once read, dismiss the notes with `sk1ll recover dismiss-notes`");
    }
}

fn report_hint(items: &[sk1ll_core::ItemRef]) -> String {
    sk1ll_daemon::local_api::blocked_hint(items)
}

/// A recovery entry: its id, item, Harness (`pull` for the repo's own
/// files), age and what it holds; with `paths`, where it was and where it
/// is kept.
fn print_recovered(e: &ConflictView, paths: bool) {
    let item = e.item.as_ref().map(ToString::to_string).unwrap_or_else(|| e.name.clone());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let age = e.displaced_at.map(|at| session::ago(now.saturating_sub(at) as i64)).unwrap_or_default();
    // Restore keeps the version a pull is Blocked on as a changed entry, and any
    // other as an overwritten one.
    // A pull, and `recover adopt` (only over a path with no Draft change),
    // keep each file they replace too: a committed version while unchanged.
    // A daemon older than `source` names a pull's entries by the Harness `pull`.
    let pull = e.source.map_or(e.harness == "pull", |source| source == Source::Pull);
    let what = match (e.recovered_state(), pull) {
        (Some(State::Overwritten), true) => "changed: your version, kept when you restored it; adopt or discard it",
        (Some(State::Overwritten), false) => "changed: your edit, kept when you overwrote it; adopt or discard it",
        (Some(State::Changed), true) => "changed: your version; `sk1ll recover adopt` it",
        (Some(State::Changed), false) => "changed: written to while or after it was set aside; adopt or discard it",
        (_, true) => "unchanged: a committed version a pull or adopt replaced; safe to discard",
        (_, false) => "unchanged: as it was when set aside",
    };
    println!("{:<28} {item:<24} {:<10} {age:<8} {what}", e.id.as_deref().unwrap_or_default(), e.harness);
    if paths {
        println!("  was at   {}", e.dest.display());
        println!("  kept in  {}", e.path.as_deref().unwrap_or(Path::new("")).display());
    }
}

fn print_import_changes(name: &str, changes: sk1ll_core::imports::ImportChanges) {
    println!("{}: {} → {}", terminal_text(name), short(&changes.locked), short(&changes.upstream));
    println!("Upstream commits:");
    if changes.commits.is_empty() {
        println!("  None");
    }
    for commit in changes.commits {
        println!("  {} {} {}", commit.sha, commit.date, terminal_text(&commit.subject));
    }
    if changes.truncated {
        println!("  Showing the first 50 commits");
    }
    println!("Changed files:");
    if changes.files.is_empty() {
        println!("  None");
    }
    for file in changes.files {
        println!("  \"{}\"", terminal_text(&file));
    }
}

/// Display untrusted metadata on one terminal line, including C1 controls.
fn terminal_text(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.chars().any(char::is_control) {
        return text.into();
    }
    let mut escaped = String::new();
    for ch in text.chars() {
        if ch.is_control() {
            escaped.extend(ch.escape_default());
        } else {
            escaped.push(ch);
        }
    }
    escaped.into()
}

/// The answer to a request, its error safe to print: it can quote names and
/// text from disk. Line ends stay, as in a parse error that shows its place.
fn answer<T>(result: std::result::Result<T, impl std::fmt::Display>) -> Result<T> {
    result.map_err(|e| {
        let text = e.to_string();
        anyhow::anyhow!("{}", text.split('\n').map(terminal_text).collect::<Vec<_>>().join("\n"))
    })
}

fn print_update(name: &str, old: Option<&str>, new: &str, changed: bool) {
    match (old, changed) {
        (_, false) => println!("{name:<24} up to date"),
        (Some(old), true) => println!("{name:<24} {} -> {}", short(old), short(new)),
        (None, true) => println!("{name:<24} vendored @ {}", short(new)),
    }
}

fn change_sym(change: ChangeKind) -> &'static str {
    match change {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
    }
}

/// `items` as command arguments.
fn spaced(items: &[sk1ll_core::ItemRef]) -> String {
    items.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

fn names(items: &[sk1ll_core::ItemRef]) -> String {
    items.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

fn confirm(question: &str) -> Result<bool> {
    write!(std::io::stdout(), "{question} [y/N] ")?;
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// A sync plan: `+` create, `~` update, `-` remove, `!` a conflict left
/// alone, or `empty` for a plan with nothing in it.
fn print_plan(s: &Session, actions: &[PlacementView], empty: &str) {
    if actions.is_empty() {
        println!("{empty}");
    }
    let skills = if actions.iter().any(|a| a.kind == "conflict" && a.item == "rule") {
        s.block(s.client.call::<ep::Skills>((), &())).ok()
    } else {
        Some(Vec::new())
    };
    for a in actions {
        let sym = match a.kind.as_str() {
            "create" => "+",
            "update" => "~",
            "remove" => "-",
            _ => "!",
        };
        let name = placement_name(&a.item, &a.name);
        let qualified = actions.iter().any(|other| {
            other.kind == "conflict"
                && other.harness == a.harness
                && matches!((a.item.as_str(), other.item.as_str()), ("skill", "rule") | ("rule", "skill"))
                && placement_name(&other.item, &other.name) == name
        }) || a.item == "rule"
            && skills.as_ref().is_none_or(|entries| unmanaged_at(entries, &a.harness, name));
        let reason = conflict_reason(&a.harness, &a.item, name, a.reason.as_deref(), qualified);
        println!("{sym} {:<10} {}{reason}", a.harness, placement_what(&a.item, &a.name, &a.dest));
    }
}

/// A conflict's reason as printed after it, `  (<reason>; <what to run>)`:
/// an edit by hand to managed content names the exact command that takes
/// it into the repo, or says where block edits go. `kind`: `skill`, `rule`
/// or `instructions`.
fn conflict_reason(harness: &str, kind: &str, name: &str, reason: Option<&str>, qualified: bool) -> String {
    let Some(reason) = reason else { return String::new() };
    let hint = match adopt_command(harness, kind, name, Some(reason), qualified) {
        Some(adopt) => format!("; `{adopt}` it into the repo, or overwrite it with `sk1ll sync --force`"),
        None if kind == "instructions" && reason.ends_with(sk1ll_core::sync::EDITED) => {
            "; move the edits into instructions/, or overwrite them with `sk1ll sync --force`".into()
        }
        None => String::new(),
    };
    format!("  ({reason}{hint})")
}

/// `sk1ll adopt <harness> <name>` for a skill or rule edited by hand in a harness.
fn adopt_command(harness: &str, kind: &str, name: &str, reason: Option<&str>, qualified: bool) -> Option<String> {
    if kind == "instructions" || !reason?.ends_with(sk1ll_core::sync::EDITED) {
        return None;
    }
    let name = if qualified { format!("{kind}:{name}") } else { name.to_string() };
    Some(format!("sk1ll adopt {} {}", session::shell_arg(harness), session::shell_arg(&name)))
}

fn placement_name<'a>(kind: &str, name: &'a str) -> &'a str {
    if kind == "rule" { name.strip_suffix(".md").unwrap_or(name) } else { name }
}

fn unmanaged_at(skills: &[ContentEntry], harness: &str, name: &str) -> bool {
    skills.iter().any(|skill| {
        skill.kind == ContentType::Unmanaged
            && skill.name == name
            && skill.variants.iter().flat_map(|v| &v.locations).any(|l| l.harness == harness)
    })
}

fn unmanaged_skills_for_hints(s: &Session, conflicts: &[ConflictView]) -> Option<Vec<ContentEntry>> {
    if conflicts.iter().any(|e| e.conflict_kind == Some(ConflictKind::Rule)) {
        s.block(s.client.call::<ep::Skills>((), &())).ok()
    } else {
        Some(Vec::new())
    }
}

fn ambiguous_conflict(conflicts: &[ConflictView], entry: &ConflictView, skills: Option<&[ContentEntry]>) -> bool {
    conflicts.iter().any(|other| {
        other.harness == entry.harness
            && other.name == entry.name
            && matches!(
                (entry.conflict_kind, other.conflict_kind),
                (Some(ConflictKind::Skill), Some(ConflictKind::Rule))
                    | (Some(ConflictKind::Rule), Some(ConflictKind::Skill))
            )
    }) || entry.conflict_kind == Some(ConflictKind::Rule)
        && skills.is_none_or(|entries| unmanaged_at(entries, &entry.harness, &entry.name))
}

/// `n` and the noun for it: `1 conflict`, `2 conflicts`.
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a placement is, as `status`, `sync --dry-run` and `sync` print it:
/// a skill by name, a rule or a block of rules with where it goes.
fn placement_what(kind: &str, name: &str, dest: &Path) -> String {
    match kind {
        "skill" => name.to_string(),
        "rule" => format!("rule {} -> {}", name.strip_suffix(".md").unwrap_or(name), dest.display()),
        _ => format!("instructions [{name}] -> {}", dest.display()),
    }
}

/// The names of `items`, comma-separated: `git, style`.
fn names_only(items: &[sk1ll_core::ItemRef]) -> String {
    items.iter().map(sk1ll_core::ItemRef::name).collect::<Vec<_>>().join(", ")
}

/// `sk1ll add` of a link to a skill bundled with sk1ll whose fetch failed:
/// the bundled skill to add instead, and the fetch error to report. Any other
/// failure, or a link narrowed with `--path` or `--ref`, is returned as is.
fn bundled_fallback(link: &str, narrowed: bool, e: anyhow::Error) -> Result<(&'static str, anyhow::Error)> {
    let msg = e.to_string();
    let fetch_failed = msg.contains("`git clone ") || msg.contains("`git fetch ");
    match sk1ll_core::bundled::for_link(link) {
        Some(bundled) if fetch_failed && !narrowed => Ok((bundled, e)),
        _ => Err(e),
    }
}

fn print_bundled(fetch_error: &anyhow::Error, name: &str) {
    let reason = fetch_error.to_string();
    eprintln!("could not fetch the link: {}", terminal_text(reason.lines().next().unwrap_or_default()));
    println!("added the copy bundled with sk1ll {} as the personal skill {name}", sk1ll_core::VERSION);
    println!(
        "it won't follow upstream; to import it instead, delete personal/{name} and run `sk1ll add` again once the link works"
    );
}

/// Fetching a source failed: keep git's message and say what to check.
fn fetch_hint(e: impl Into<anyhow::Error>) -> anyhow::Error {
    const HINT: &str = "Check the repository URL and your git credentials (SSH agent / credential helper).";
    let e = e.into();
    let raw = e.to_string();
    let msg = terminal_text(&raw);
    if (msg.contains("`git clone ") || msg.contains("`git fetch ")) && !msg.contains(HINT) {
        return anyhow::anyhow!("{msg}\n{HINT}");
    }
    match msg {
        std::borrow::Cow::Borrowed(_) => e,
        std::borrow::Cow::Owned(msg) => anyhow::anyhow!(msg),
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(10)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documented_commands_and_flags_exist() {
        // The Commands table in README.md and the Pull flags in its workflow.
        let cli = Cli::command();
        cli.clone().debug_assert();
        let contracts: &[(&[&str], &[&str])] = &[
            (&[], &["repo", "machine-config", "assignment"]),
            (&["setup"], &[]),
            (&["init"], &[]),
            (&["add"], &["path", "name", "ref", "list", "with", "require"]),
            (&["update"], &["force", "dry-run"]),
            (&["remove"], &["force", "yes"]),
            (&["fork"], &[]),
            (&["new"], &["description"]),
            (&["edit"], &[]),
            (&["rename"], &[]),
            (&["delete"], &["yes"]),
            (&["list"], &["json", "unmanaged"]),
            (&["repair-ids"], &[]),
            (&["lint"], &["json", "strict"]),
            (&["explain"], &["harness", "json"]),
            (&["relations"], &["json"]),
            (&["requires"], &["remove", "source"]),
            (&["recommends"], &["remove", "source"]),
            (&["status"], &[]),
            (&["sync"], &["dry-run", "force"]),
            (&["render"], &[]),
            (&["harnesses"], &["all"]),
            (&["harnesses", "enable"], &[]),
            (&["harnesses", "disable"], &["take-out"]),
            (&["harnesses", "add"], &["skills", "instructions", "format", "mode"]),
            (&["harnesses", "remove"], &["take-out"]),
            (&["harnesses", "rename"], &["replace"]),
            (&["harnesses", "confirm"], &["yes"]),
            (&["assign"], &["default-skills", "default-rules", "all", "machine", "copy-from", "from", "yes"]),
            (&["assignments", "history"], &["limit", "before", "origin", "harness", "item", "json"]),
            (&["assignments", "show"], &["json"]),
            (&["assignments", "diff"], &["json"]),
            (&["assignments", "undo"], &["include-changed", "dry-run", "yes", "json"]),
            (&["assignments", "restore"], &["dry-run", "yes", "json"]),
            (&["assignments", "snapshot", "save"], &["revision"]),
            (&["assignments", "snapshot", "list"], &["json"]),
            (&["assignments", "snapshot", "rename"], &[]),
            (&["assignments", "snapshot", "delete"], &["yes"]),
            (&["conflicts"], &[]),
            (&["adopt"], &[]),
            (
                &["recover", "list"],
                &["paths", "groups", "group", "reason", "item", "since", "until", "changed", "sizes", "json"],
            ),
            (&["recover", "adopt"], &["group", "all", "dry-run", "yes"]),
            (&["recover", "discard"], &["all", "yes", "group", "dry-run", "include-changed"]),
            (&["recover", "export"], &["group", "all"]),
            (&["recover", "dismiss-notes"], &[]),
            (&["draft"], &[]),
            (&["diff"], &[]),
            (&["commit"], &["all", "push"]),
            (&["push"], &[]),
            (&["restore"], &["all"]),
            (&["pull"], &["keep", "keep-all"]),
            (&["clone"], &[]),
            (&["backup", "set"], &[]),
            (&["backup", "remove"], &[]),
            (&["backup", "auto"], &[]),
            (&["backup", "check"], &[]),
            (&["peer", "list"], &[]),
            (&["peer", "add"], &["yes"]),
            (&["peer", "accept"], &["yes"]),
            (&["peer", "decline"], &[]),
            (&["peer", "remove"], &[]),
            (&["peer", "allow"], &[]),
            (&["peer", "disallow"], &[]),
            (&["peer", "listen"], &["off"]),
            (&["peer", "serve"], &[]),
            (&["resolve"], &["ours", "theirs", "file", "message", "dry-run", "yes"]),
            (&["daemon"], &[]),
            (&["completions"], &[]),
        ];
        for &(path, flags) in contracts {
            let command = path.iter().fold(&cli, |command, name| {
                command.find_subcommand(name).unwrap_or_else(|| panic!("missing command {path:?}"))
            });
            for flag in flags {
                assert!(command.get_arguments().any(|arg| arg.get_long() == Some(flag)), "{path:?} lacks --{flag}");
            }
        }
    }
}
