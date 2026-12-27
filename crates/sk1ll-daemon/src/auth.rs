//! What the daemon's git processes get from the environment.

use sk1ll_core::git::config_env::merge_config_env;
pub use sk1ll_core::redact::redact;

/// Environment that keeps git's read commands from writing the index: no
/// opportunistic refresh by `git status` (`GIT_OPTIONAL_LOCKS`) nor by
/// `git diff` (`diff.autoRefreshIndex`). The daemon's readers run git without
/// the engine mutex, and a reader holding `index.lock` for that refresh
/// would make a commit or pull running at that moment fail. Merged with any
/// `GIT_CONFIG_*` entries already in this process's environment. Apply it to
/// the process before any thread starts.
pub fn git_read_only_env() -> Vec<(String, String)> {
    let mut env = merge_config_env(|k| std::env::var(k).ok(), "diff.autoRefreshIndex", "false");
    env.push(("GIT_OPTIONAL_LOCKS".to_string(), "0".to_string()));
    env
}
