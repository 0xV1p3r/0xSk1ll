//! The daemon's first start after an upgrade from sk1ll 0.3.0, which kept a
//! standalone Machine's Assignment in the cache directory.

use sk1ll_core::{Assignment, ItemId};
use sk1ll_testkit::daemon::{DaemonMachine, HARNESS};
use sk1ll_testkit::{Skill, SkillsRepo, eventually, write};

#[tokio::test]
async fn the_daemon_moves_the_old_assignment_before_it_reconciles() {
    let mut m = DaemonMachine::new("solo", env!("CARGO_BIN_EXE_sk1ll-daemon")).with_env("SK1LL_NOTIFICATIONS", "0");
    let repo = SkillsRepo::init(m.repo());
    repo.skill(Skill::new("off").id("off"));
    repo.skill(Skill::new("on").id("on"));
    repo.commit_all("skills");
    let old = m.home.cache_dir().join("assignment.json");

    // Not a silent start with everything enabled.
    write(&old, "{ not json");
    m.start_fails().await;
    assert!(m.log().contains("fix or remove the old file"), "{}", m.log());
    assert!(!m.skills().join("on").exists() && old.exists() && !m.assignment_path().exists());

    let mut assignment = Assignment::default();
    assignment.set_skill(HARNESS, &"off".parse::<ItemId>().unwrap(), false);
    assignment.save(&old).unwrap();
    m.start().await;
    eventually(|| async { m.skills().join("on/SKILL.md").is_file().then_some(()) }).await;
    assert!(!m.skills().join("off").exists());
    assert_eq!(Assignment::load(&m.assignment_path()).unwrap(), assignment);
    assert!(!old.exists());
}
