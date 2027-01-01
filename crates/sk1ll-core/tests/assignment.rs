//! `Assignment::apply`: the one transition every Assignment write goes
//! through.

use sk1ll_core::assignment::{Applied, ExistingItems, InvalidToggle, Materialized, Toggle, ToggleKind};
use sk1ll_core::{Assignment, Collections, HarnessAssignment, ItemId};

use ToggleKind::{NewRulesDefault, NewSkillsDefault, Rule, Skill};

fn id(s: &str) -> ItemId {
    s.parse().unwrap()
}

fn toggle<'a>(harness: &'a str, kind: ToggleKind, item_id: Option<&'a ItemId>, value: Option<bool>) -> Toggle<'a> {
    Toggle { harness, kind, item_id, value }
}

/// An Assignment where a harness without an entry has everything off.
fn all_off() -> Assignment {
    Assignment { new_harnesses_default: false, ..Assignment::default() }
}

/// An Assignment whose new harnesses start on, and one whose start off, each
/// with one harness `h` whose skill `a` is explicitly on and rule `r` explicitly off.
fn both() -> [(&'static str, Assignment); 2] {
    let with_entry = |mut a: Assignment| {
        a.set_skill("h", &id("a"), true);
        a.set_rule("h", &id("r"), false);
        a
    };
    [("on", with_entry(Assignment::default())), ("off", with_entry(all_off()))]
}

#[test]
fn a_harness_without_an_entry_has_the_new_harnesses_default() {
    for (name, a, enabled) in [("on", Assignment::default(), true), ("off", all_off(), false)] {
        assert_eq!(a.value("new", NewSkillsDefault, None), Some(enabled), "{name}");
        assert_eq!(a.value("new", NewRulesDefault, None), Some(enabled), "{name}");
        assert_eq!(a.value("new", Skill, Some(&id("a"))), None, "{name}: no explicit toggle");
        assert_eq!(a.skill_enabled("new", Some(&id("a")), &Collections::default()), enabled, "{name}");
        assert_eq!(a.rule_enabled("new", Some(&id("r")), &Collections::default()), enabled, "{name}");
    }
}

/// Each row: the Assignment, a change to harness `new` (which has no entry),
/// what `apply` returns, and the entry `new` has afterwards (`None`: still none).
#[test]
fn the_first_change_to_a_harness_without_an_entry_starts_from_what_it_had() {
    let x = id("x");
    let existing = ExistingItems::new([id("x"), id("y")], [id("r")]);
    let entry = |defaults: bool, skills: &[(&str, bool)]| {
        let mut h = HarnessAssignment::uniform(defaults);
        h.skills = skills.iter().map(|(s, v)| (id(s), *v)).collect();
        h
    };
    let materialized = |value| ["x", "y"].map(|s| Materialized { kind: Skill, item_id: id(s), value }).to_vec();
    type Case<'a> = (&'a str, Assignment, Toggle<'a>, Option<Applied>, Option<HarnessAssignment>);
    let cases: Vec<Case> = vec![
        (
            "off: turning an item on",
            all_off(),
            toggle("new", Skill, Some(&x), Some(true)),
            Some(Applied { earlier: None, materialized: vec![] }),
            Some(entry(false, &[("x", true)])),
        ),
        (
            "on: turning an item off",
            Assignment::default(),
            toggle("new", Skill, Some(&x), Some(false)),
            Some(Applied { earlier: None, materialized: vec![] }),
            Some(entry(true, &[("x", false)])),
        ),
        (
            "an explicit toggle equal to the default is still one",
            all_off(),
            toggle("new", Skill, Some(&x), Some(false)),
            Some(Applied { earlier: None, materialized: vec![] }),
            Some(entry(false, &[("x", false)])),
        ),
        ("clearing a toggle it lacks changes nothing", all_off(), toggle("new", Skill, Some(&x), None), None, None),
        (
            "off: a default it already has changes nothing",
            all_off(),
            toggle("new", NewSkillsDefault, None, Some(false)),
            None,
            None,
        ),
        (
            "on: a default it already has changes nothing",
            Assignment::default(),
            toggle("new", NewSkillsDefault, None, Some(true)),
            None,
            None,
        ),
        (
            "off: flipping a default materializes the inherited off",
            all_off(),
            toggle("new", NewSkillsDefault, None, Some(true)),
            Some(Applied { earlier: Some(false), materialized: materialized(false) }),
            Some(HarnessAssignment { new_skills_default: true, ..entry(false, &[("x", false), ("y", false)]) }),
        ),
        (
            "on: flipping a default materializes the inherited on",
            Assignment::default(),
            toggle("new", NewSkillsDefault, None, Some(false)),
            Some(Applied { earlier: Some(true), materialized: materialized(true) }),
            Some(HarnessAssignment { new_skills_default: false, ..entry(true, &[("x", true), ("y", true)]) }),
        ),
    ];
    for (name, mut a, change, applied, after) in cases {
        assert_eq!(a.apply(change, &existing).unwrap(), applied, "{name}");
        assert_eq!(a.harnesses.get("new"), after.as_ref(), "{name}");
    }
}

/// Each row: a change to `h` (see [`both`]), the items that exist, what
/// `apply` returns in either Assignment, and the explicit skill and rule
/// toggles `h` has afterwards.
#[test]
fn a_changed_default_gives_existing_items_without_a_toggle_their_current_value() {
    let (a, b, r, s) = (id("a"), id("b"), id("r"), id("s"));
    type Toggles = (&'static [(&'static str, bool)], &'static [(&'static str, bool)]);
    let cases: Vec<(&str, Toggle, ExistingItems, Option<Applied>, Toggles)> = vec![
        (
            "skills: an existing item without a toggle keeps its value, explicit ones and rules stay",
            toggle("h", NewSkillsDefault, None, Some(false)),
            ExistingItems::new([a.clone(), b.clone()], [r.clone(), s.clone()]),
            Some(Applied {
                earlier: Some(true),
                materialized: vec![Materialized { kind: Skill, item_id: b.clone(), value: true }],
            }),
            (&[("a", true), ("b", true)], &[("r", false)]),
        ),
        (
            "rules",
            toggle("h", NewRulesDefault, None, Some(false)),
            ExistingItems::new([a.clone(), b.clone()], [r.clone(), s.clone()]),
            Some(Applied {
                earlier: Some(true),
                materialized: vec![Materialized { kind: Rule, item_id: s.clone(), value: true }],
            }),
            (&[("a", true)], &[("r", false), ("s", true)]),
        ),
        (
            "no existing items: the default changes for every item without a toggle",
            toggle("h", NewSkillsDefault, None, Some(false)),
            ExistingItems::default(),
            Some(Applied { earlier: Some(true), materialized: vec![] }),
            (&[("a", true)], &[("r", false)]),
        ),
        (
            "an item toggle materializes nothing",
            toggle("h", Skill, Some(&b), Some(false)),
            ExistingItems::new([a.clone(), b.clone()], [r.clone(), s.clone()]),
            Some(Applied { earlier: None, materialized: vec![] }),
            (&[("a", true), ("b", false)], &[("r", false)]),
        ),
        (
            "clearing a toggle returns its value",
            toggle("h", Rule, Some(&r), None),
            ExistingItems::new([a.clone(), b.clone()], [r.clone(), s.clone()]),
            Some(Applied { earlier: Some(false), materialized: vec![] }),
            (&[("a", true)], &[]),
        ),
        (
            "setting a toggle to its value changes nothing",
            toggle("h", Skill, Some(&a), Some(true)),
            ExistingItems::new([a.clone(), b.clone()], [r.clone(), s.clone()]),
            None,
            (&[("a", true)], &[("r", false)]),
        ),
    ];
    let toggles = |t: &[(&str, bool)]| t.iter().map(|(s, v)| (id(s), *v)).collect();
    for (name, change, existing, applied, (skills, rules)) in cases {
        // The first `h` has every default on; give the other one the same.
        let [(_, mut on), (_, mut off)] = both();
        off.harnesses.get_mut("h").unwrap().new_skills_default = true;
        off.harnesses.get_mut("h").unwrap().new_rules_default = true;
        for (which, a) in [("on", &mut on), ("off", &mut off)] {
            assert_eq!(a.apply(change, &existing).unwrap(), applied, "{name} ({which})");
            let h = &a.harnesses["h"];
            assert_eq!(h.skills, toggles(skills), "{name} ({which})");
            assert_eq!(h.rules, toggles(rules), "{name} ({which})");
        }
    }
}

/// Each row: a change. Undo sets the earlier value `apply` returned again:
/// the value is back and so is every item's effective value, though
/// materialized toggles stay (they hold the values the items had anyway).
#[test]
fn setting_the_earlier_value_again_undoes_a_change() {
    let (a, b, r) = (id("a"), id("b"), id("r"));
    let existing = ExistingItems::new([a.clone(), b.clone()], [r.clone()]);
    let changes = [
        toggle("h", Skill, Some(&a), Some(false)),
        toggle("h", Skill, Some(&b), Some(false)),
        toggle("h", Rule, Some(&r), None),
        toggle("h", NewSkillsDefault, None, Some(false)),
        toggle("h", NewRulesDefault, None, Some(true)),
        toggle("other", NewSkillsDefault, None, Some(true)),
        toggle("other", NewRulesDefault, None, Some(false)),
        toggle("other", Skill, Some(&a), Some(true)),
    ];
    let effective = |x: &Assignment, harness: &str| {
        let skills = [&a, &b].map(|id| x.skill_enabled(harness, Some(id), &Collections::default()));
        (skills, x.rule_enabled(harness, Some(&r), &Collections::default()))
    };
    for (which, original) in both() {
        for change in changes {
            let name = format!("{which}: {change:?}");
            let mut x = original.clone();
            let Some(applied) = x.apply(change, &existing).unwrap() else {
                assert_eq!(x, original, "{name}: a no-op changes nothing");
                continue;
            };
            assert!(change.kind.restorable(applied.earlier), "{name}");
            let undo = Toggle { value: applied.earlier, ..change };
            let undone = x.apply(undo, &existing).unwrap().expect("an undo changes something");
            assert_eq!(undone.earlier, change.value, "{name}: undoing the undo redoes the change");
            assert!(undone.materialized.is_empty(), "{name}: the change materialized them already");
            let value = |x: &Assignment| x.value(change.harness, change.kind, change.item_id);
            assert_eq!(value(&x), value(&original), "{name}");
            assert_eq!(effective(&x, change.harness), effective(&original, change.harness), "{name}");
        }
    }
}

#[test]
fn only_an_item_toggle_or_a_default_with_a_value_can_be_restored() {
    for (kind, earlier, restorable) in [
        (Skill, None, true),
        (Rule, Some(false), true),
        (NewSkillsDefault, Some(true), true),
        (NewRulesDefault, None, false),
    ] {
        assert_eq!(kind.restorable(earlier), restorable, "{kind:?} {earlier:?}");
    }
}

/// Each row: a change of the wrong shape, and why. Nothing is changed.
#[test]
fn a_change_of_the_wrong_shape_is_refused() {
    let x = id("x");
    let cases = [
        (
            toggle("h", Skill, None, Some(true)),
            InvalidToggle::MissingItemId,
            "skill, rule and collection toggles need an `item_id`",
        ),
        (
            toggle("h", Rule, None, None),
            InvalidToggle::MissingItemId,
            "skill, rule and collection toggles need an `item_id`",
        ),
        (
            toggle("h", NewSkillsDefault, Some(&x), Some(true)),
            InvalidToggle::UnexpectedItemId,
            "defaults take no `item_id`",
        ),
        (toggle("h", NewRulesDefault, Some(&x), None), InvalidToggle::UnexpectedItemId, "defaults take no `item_id`"),
        (
            toggle("h", NewSkillsDefault, None, None),
            InvalidToggle::MissingValue,
            "defaults need `enabled`: true or false",
        ),
    ];
    for (which, original) in both() {
        for (change, error, message) in cases {
            assert_eq!(change.validate(), Err(error), "{which}: {change:?}");
            assert_eq!(error.to_string(), message);
            let mut a = original.clone();
            assert_eq!(
                a.apply(change, &ExistingItems::new([x.clone()], [x.clone()])),
                Err(error),
                "{which}: {change:?}"
            );
            assert_eq!(a, original, "{which}: {change:?}");
        }
    }
}

#[test]
fn registering_a_harness_gives_it_the_entry_it_had_without_one() {
    for (which, mut a, enabled) in [("on", Assignment::default(), true), ("off", all_off(), false)] {
        assert!(a.add_harness("h"), "{which}");
        assert_eq!(a.harnesses.get("h"), Some(&HarnessAssignment::uniform(enabled)), "{which}");
        a.set_skill("h", &id("x"), !enabled);
        assert!(!a.add_harness("h"), "{which}: it has one");
        assert_eq!(a.harnesses["h"].skills.len(), 1, "{which}: it keeps it");
    }
}
