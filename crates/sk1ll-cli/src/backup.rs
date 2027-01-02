//! `sk1ll backup`: the optional Git remote the repo's history is copied to.

use anyhow::Result;
use clap::Subcommand;
use sk1ll_daemon::local_api::endpoints as ep;
use sk1ll_daemon::local_api::{BackupChange, BackupState, BackupView};

use crate::session::{Session, utc};
use crate::{Switch, short, terminal_text};

#[derive(Subcommand)]
pub(crate) enum BackupCmd {
    /// Back up to this Git remote, in place of any other
    Set {
        /// Any URL or path `git push` takes
        url: String,
    },
    /// Back up nowhere (the remote keeps what it has)
    Remove,
    /// Choose when to push to the backup
    Mode { mode: Mode },
    /// Push every commit on its own, or only with `sk1ll push`
    Auto { state: Switch },
    /// Fetch from the backup to see where it stands, applying nothing
    Check,
}

#[derive(Clone, clap::ValueEnum)]
pub(crate) enum Mode {
    Manual,
    OnCommit,
    Automatic,
}

pub(crate) fn run(s: &Session, command: Option<BackupCmd>) -> Result<()> {
    let change = |change| s.block(s.client.call::<ep::ChangeBackup>((), &change));
    let view = match command {
        None => s.status.backup.clone(),
        Some(BackupCmd::Check) => s.block(s.client.call::<ep::CheckBackup>((), &()))?,
        Some(BackupCmd::Set { url }) => change(BackupChange::Set { url })?,
        Some(BackupCmd::Remove) => change(BackupChange::Remove)?,
        Some(BackupCmd::Mode { mode }) => change(match mode {
            Mode::OnCommit => BackupChange::OnCommit,
            Mode::Automatic => BackupChange::Automatic { enabled: true },
            Mode::Manual => BackupChange::Automatic { enabled: false },
        })?,
        Some(BackupCmd::Auto { state }) => change(BackupChange::Automatic { enabled: state.on() })?,
    };
    match view {
        Some(view) => print(&view),
        None => println!("no backup; `sk1ll backup set <url>` names a Git remote for one"),
    }
    Ok(())
}

fn print(view: &BackupView) {
    println!("backup: {}", terminal_text(&view.url));
    println!("{}", state(view));
    println!("{}", confirmed(view));
    println!(
        "commits are pushed {}",
        if view.on_commit {
            "once when you commit a Draft"
        } else if view.automatic {
            "on their own"
        } else {
            "with `sk1ll push`"
        }
    );
}

fn state(view: &BackupView) -> String {
    if view.authorization_required {
        let retry = if view.state == BackupState::Pending { "sk1ll push" } else { "sk1ll backup check" };
        return format!("backup needs authorization. Retry with `{retry}`");
    }
    let state = match view.state {
        BackupState::Current => "it has every commit of this Machine",
        BackupState::Pending if view.automatic => "this Machine has commits it doesn't have yet",
        BackupState::Pending => "this Machine has commits it doesn't have yet; `sk1ll push` sends them",
        BackupState::Ahead => "it has newer commits; `sk1ll pull` applies them",
        BackupState::Diverged => "it and this Machine each have commits the other lacks; run `sk1ll resolve backup`",
        BackupState::Unrelated => "it holds another repo, so nothing goes there; name another with `sk1ll backup set`",
        BackupState::Refused => "it refused this Machine's commits",
    };
    match &view.error {
        Some(error) => {
            format!("{state}\nit could not be reached: {}", terminal_text(error.lines().next().unwrap_or_default()))
        }
        None => state.into(),
    }
}

fn confirmed(view: &BackupView) -> String {
    match &view.confirmed {
        Some(c) => format!("last confirmed commit: {} at {}", short(&c.commit), utc(c.at)),
        None => "no commit of this Machine is confirmed there yet".into(),
    }
}

/// What `sk1ll status` says about it, on one line; nothing while all is well.
pub(crate) fn status_line(view: &BackupView) -> Option<String> {
    let first = state(view).replace('\n', "; ");
    (view.authorization_required || view.state != BackupState::Current || view.error.is_some())
        .then(|| format!("backup: {first} ({})", confirmed(view)))
}
