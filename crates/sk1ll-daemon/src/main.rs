use anyhow::Result;
use clap::{Parser, Subcommand};
use sk1ll_daemon::Config;

/// The 0xSk1ll daemon. `sk1ll daemon` runs the same thing.
#[derive(Parser)]
#[command(name = "sk1ll-daemon", version = sk1ll_core::VERSION)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run in the foreground (the default)
    Run,
    /// What a linked Machine runs here over SSH: pipes its connection to the
    /// running daemon. `sk1ll peer serve` is the same
    PeerServe,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = Config::from_env()?;
    // SAFETY: single-threaded here, before the runtime starts. Git (run by
    // core and the daemon) must fail instead of prompting.
    unsafe { sk1ll_daemon::prepare_process(&cfg)? };
    sk1ll_daemon::init_logging();
    match cli.cmd.unwrap_or(Cmd::Run) {
        Cmd::Run => tokio::runtime::Runtime::new()?.block_on(sk1ll_daemon::run(cfg)),
        Cmd::PeerServe => sk1ll_daemon::serve_peer(&cfg.running_peer_socket()),
    }
}
