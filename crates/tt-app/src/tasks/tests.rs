use std::collections::BTreeMap;

use chrono::DateTime;

use super::*;

fn task(id: i64, name: &str, kind: TaskKind, profile: Option<i64>, archived: bool) -> Task {
    let at = DateTime::<Utc>::UNIX_EPOCH;
    Task {
        id: TaskId(id),
        name: name.to_owned(),
        description: None,
        kind,
        accounting_id: profile.map(AccountingId),
        created_at: at,
        archived_at: archived.then_some(at),
    }
}

fn profile(id: i64, name: &str, active: bool) -> Accounting {
    Accounting {
        id: AccountingId(id),
        name: name.to_owned(),
        attributes: BTreeMap::new(),
        is_active: active,
        created_at: DateTime::<Utc>::UNIX_EPOCH,
    }
}

#[test]
fn names_are_trimmed_required_and_unique_under_case_folding() {
    let tasks = [
        task(1, "Dev", TaskKind::Work, None, false),
        task(2, "Übergabe", TaskKind::Work, None, true),
    ];
    assert_eq!(
        checked_name(&tasks, None, "  Review "),
        Ok("Review".to_owned())
    );
    assert_eq!(checked_name(&tasks, None, "   "), Err(NameError::Empty));
    assert_eq!(
        checked_name(&tasks, None, "übergabe"),
        Err(NameError::Taken),
        "an archived task's name is taken too"
    );
    assert_eq!(
        checked_name(&tasks, Some(TaskId(3)), "DEV"),
        Err(NameError::Taken)
    );
    assert_eq!(
        checked_name(&tasks, Some(TaskId(1)), "DEV"),
        Ok("DEV".to_owned()),
        "a task may change the case of its own name"
    );
}

#[test]
fn the_table_lists_active_tasks_by_name_and_archived_ones_on_request() {
    let tasks = [
        task(1, "meetings", TaskKind::Work, Some(1), false),
        task(2, "Urlaub", TaskKind::Vacation, None, false),
        task(3, "Archive Me", TaskKind::Work, Some(2), true),
        task(4, "Code Review", TaskKind::Work, Some(2), false),
    ];
    let profiles = [profile(1, "Internal", true), profile(2, "Apollo", false)];
    let names = |rows: Vec<TaskRow>| -> Vec<String> { rows.into_iter().map(|r| r.name).collect() };
    assert_eq!(
        names(rows(&tasks, &profiles, false, Lang::En)),
        ["Code Review", "meetings", "Urlaub"]
    );
    let all = rows(&tasks, &profiles, true, Lang::De);
    assert_eq!(
        names(all.clone()),
        ["Code Review", "meetings", "Urlaub", "Archive Me"]
    );
    assert_eq!(
        all[2],
        TaskRow {
            id: TaskId(2),
            name: "Urlaub".to_owned(),
            kind: "Urlaub".to_owned(),
            accounting: String::new(),
            status: "Aktiv".to_owned(),
        }
    );
    assert_eq!(all[3].status, "Archiviert");
    assert_eq!(
        all[0].accounting, "Apollo",
        "a deleted profile still names the link"
    );
}

#[test]
fn the_profile_choices_keep_a_deleted_link() {
    let profiles = [
        profile(1, "Internal", true),
        profile(2, "Apollo", false),
        profile(3, "Zeus", true),
    ];
    let plain = accounting_choices(&profiles, None, Lang::En);
    assert_eq!(plain.labels, ["None", "Internal", "Zeus"]);
    assert_eq!(
        plain.ids,
        [None, Some(AccountingId(1)), Some(AccountingId(3))]
    );
    let linked = accounting_choices(&profiles, Some(AccountingId(2)), Lang::De);
    assert_eq!(
        linked.labels,
        ["Keine", "Internal", "Apollo (gelöscht)", "Zeus"]
    );
    assert_eq!(linked.ids[2], Some(AccountingId(2)));
}

#[test]
fn kinds_have_labels_in_both_languages() {
    for lang in Lang::ALL {
        let labels: Vec<&str> = TaskKind::ALL.iter().map(|k| kind_label(*k, lang)).collect();
        assert!(labels.iter().all(|l| !l.contains('.')), "{labels:?}");
    }
    assert_eq!(kind_label(TaskKind::TimeOff, Lang::De), "Freistellung");
}
