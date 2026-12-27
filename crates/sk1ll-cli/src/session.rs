//! Where every command's requests go ([`Session`]): the running daemon, or
//! an engine in this process.

use std::path::Path;

use anyhow::{Result, bail};
use sk1ll_daemon::Config;
use sk1ll_daemon::client::Client;
use sk1ll_daemon::local_api::StatusView;

use crate::{Cli, Cmd};

pub(crate) fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread().enable_all().build()?)
}

/// The daemon's config, with the CLI's `--machine-config` / `--assignment`.
pub(crate) fn daemon_config(cli: &Cli) -> Result<Config> {
    let mut cfg = Config::from_env()?;
    cfg.repo = cli.repo.clone();
    if let Some(p) = &cli.daemon_state {
        cfg.state = p.clone();
    }
    if let Some(p) = &cli.machine_config {
        cfg.machine_config = p.clone();
    }
    if let Some(p) = &cli.assignment {
        cfg.assignment = p.clone();
        cfg.assignment_chosen = true;
    }
    if let Some(p) = &cli.daemon_socket {
        cfg.socket = p.clone();
        cfg.socket_chosen = true;
    }
    Ok(cfg)
}

pub(crate) fn client(cli: &Cli) -> Result<Client> {
    Ok(Client::new(daemon_config(cli)?.running_socket()))
}

pub(crate) fn shell_arg(arg: &str) -> String {
    if !arg.is_empty() && arg.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~:/%+=@".contains(&b)) {
        arg.into()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// Unix seconds as `YYYY-MM-DD HH:MM:SS UTC`.
pub(crate) fn utc(secs: i64) -> String {
    let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// How long ago `at` (Unix seconds) was.
pub(crate) fn since(at: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    ago(now - at)
}

pub(crate) fn ago(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => format!("{s}s ago"),
        s if s < 3600 => format!("{}m ago", s / 60),
        s if s < 86400 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

/// Where a command's requests go: the running daemon when it manages the
/// repo, else an engine started in this process for the command (see
/// [`sk1ll_daemon::local`]). Either way, the same local API.
///
/// One engine at a time manages a Machine, whatever repo it is for: a
/// command that changes something runs only where it holds the machine
/// lock. One that only reads ([`Access::Read`]) starts a read-only engine,
/// which holds no lock and changes nothing, so it answers beside another.
pub(crate) struct Session {
    /// The engine in this process, if no daemon serves the command.
    engine: Option<sk1ll_daemon::local::Engine>,
    pub(crate) client: Client,
    pub(crate) status: StatusView,
    rt: tokio::runtime::Runtime,
}

/// What a command does to the Machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// Only reads: a preview, a listing.
    Read,
    /// May change the repo, the harnesses or the Assignment.
    Write,
}

impl Session {
    /// The session for a command about `repo`. A daemon that isn't
    /// running (no socket, or connection refused) means an engine in this
    /// process; any other failure to talk to the daemon is an error, since
    /// one may well be running. A daemon that manages another repo is the
    /// Machine's engine: a command that only reads runs beside it, read-only;
    /// one that changes something is refused.
    pub(crate) fn open(cli: &Cli, repo: &Path, access: Access) -> Result<Self> {
        let (rt, daemon) = Self::daemon(cli)?;
        // A repo asked for by name has to be there (only `init` makes one),
        // unless the daemon serves it.
        let missing = || {
            if cli.repo.is_some()
                && !repo.is_dir()
                && !matches!(cli.cmd, Cmd::Peer { .. } | Cmd::Setup | Cmd::Clone { .. })
            {
                bail!(
                    "no such directory: {} (from --repo or SK1LL_REPO); create a skills repo there with `sk1ll init \
                     {}`",
                    repo.display(),
                    repo.display()
                );
            }
            Ok(())
        };
        if let Some((client, status)) = daemon {
            if same_path(&status.repo, repo) {
                return Ok(Self { engine: None, client, status, rt });
            }
            missing()?;
            if access == Access::Write {
                bail!(
                    "the sk1ll daemon manages {} on this Machine, so it alone changes its harnesses and \
                     Assignment; select that repo, or stop the daemon to work on {}",
                    status.repo.display(),
                    repo.display()
                );
            }
            eprintln!(
                "note: the sk1ll daemon manages {}, not {}; reading {} in this process",
                status.repo.display(),
                repo.display(),
                repo.display()
            );
        }
        missing()?;
        let cfg = Config { repo: Some(repo.to_path_buf()), ..daemon_config(cli)? };
        let engine = {
            let _runtime = rt.enter();
            match access {
                // Takes the machine lock before reading the state file.
                Access::Write => sk1ll_daemon::local::Engine::start(cfg)?,
                Access::Read => sk1ll_daemon::local::Engine::read_only(cfg)?,
            }
        };
        let client = engine.client().clone();
        let status = rt.block_on(client.status())?;
        Ok(Self { engine: Some(engine), client, status, rt })
    }

    /// For a command about the Machine rather than a repo: the running
    /// daemon whatever it manages, else an engine for the selected repo.
    pub(crate) fn any(cli: &Cli, access: Access) -> Result<Self> {
        if let (rt, Some((client, status))) = Self::daemon(cli)? {
            return Ok(Self { engine: None, client, status, rt });
        }
        Self::open(cli, &sk1ll_daemon::locate_repo(cli.repo.as_deref(), false)?, access)
    }

    /// An engine in this process for `repo`, which needn't exist yet: for
    /// `init` and `clone` when no daemon runs. It holds the machine lock until dropped.
    pub(crate) fn for_new_repo(cli: &Cli, repo: &Path) -> Result<Self> {
        let rt = runtime()?;
        let cfg = Config { repo: Some(repo.to_path_buf()), ..daemon_config(cli)? };
        let engine = {
            let _runtime = rt.enter();
            sk1ll_daemon::local::Engine::start(cfg)?
        };
        let client = engine.client().clone();
        let status = rt.block_on(client.status())?;
        Ok(Self { engine: Some(engine), client, status, rt })
    }

    /// The running daemon, if it manages `repo`.
    pub(crate) fn daemon_for(cli: &Cli, repo: &Path) -> Result<Option<Self>> {
        let (rt, daemon) = Self::daemon(cli)?;
        Ok(daemon.filter(|(_, status)| same_path(&status.repo, repo)).map(|(client, status)| Self {
            engine: None,
            client,
            status,
            rt,
        }))
    }

    /// The repo the running daemon manages, if one runs.
    pub(crate) fn daemon_repo(cli: &Cli) -> Result<Option<std::path::PathBuf>> {
        Ok(Self::daemon(cli)?.1.map(|(_, status)| status.repo))
    }

    fn daemon(cli: &Cli) -> Result<(tokio::runtime::Runtime, Option<(Client, StatusView)>)> {
        let rt = runtime()?;
        let client = client(cli)?;
        let daemon = match rt.block_on(client.status()) {
            Ok(status) => Some((client, status)),
            Err(e) if e.is_not_running() => None,
            Err(e) => bail!(
                "cannot talk to the sk1ll daemon ({e}); not running this command without it while it may be \
                 running (check `systemctl --user status sk1ll-daemon`)"
            ),
        };
        Ok((rt, daemon))
    }

    /// Whether the engine runs in this process rather than in a daemon.
    pub(crate) fn in_process(&self) -> bool {
        self.engine.is_some()
    }

    /// Refuses a command only a running daemon can carry out: it holds the
    /// connections to other Machines.
    pub(crate) fn require_daemon(&self) -> Result<()> {
        if self.in_process() {
            bail!("this needs the running sk1ll daemon; start it with `sk1ll setup` or `sk1ll daemon`");
        }
        Ok(())
    }

    pub(crate) fn sleep(&self, time: std::time::Duration) {
        self.rt.block_on(tokio::time::sleep(time));
    }

    pub(crate) fn block<T>(&self, f: impl Future<Output = sk1ll_daemon::client::Result<T>>) -> Result<T> {
        Ok(self.rt.block_on(f)?)
    }
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(a) == canon(b)
}
