//! Task name suggestions for the timer window's input.

use tt_core::model::{Task, TaskId, names_match};

pub const MAX_SUGGESTIONS: usize = 5;

/// Active tasks whose name contains `input`, ignoring case, as Python's completer matched:
/// names that start with it first, then the most recently tracked, then by name. Empty when
/// `input` is blank or the only match is the name already typed.
pub fn suggestions(input: &str, tasks: &[Task], recent: &[TaskId]) -> Vec<String> {
    let needle = input.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let rank = |task: &Task| recent.iter().position(|id| *id == task.id);
    let mut found: Vec<(bool, Option<usize>, &Task)> = tasks
        .iter()
        .filter(|t| !t.is_archived())
        .filter_map(|t| {
            let name = t.name.to_lowercase();
            name.contains(&needle)
                .then(|| (!name.starts_with(&needle), rank(t), t))
        })
        .collect();
    found.sort_by(|a, b| {
        (a.0, a.1.is_none(), a.1, &a.2.name).cmp(&(b.0, b.1.is_none(), b.1, &b.2.name))
    });
    if let [(_, _, only)] = found.as_slice()
        && names_match(&only.name, input.trim())
    {
        return Vec::new();
    }
    found
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, _, t)| t.name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};
    use tt_core::model::NewTask;

    use super::*;

    fn task(id: i64, name: &str, archived: bool) -> Task {
        let at: DateTime<Utc> = "2026-03-10T08:00:00Z".parse().unwrap();
        let new = NewTask::new(name, at);
        Task {
            id: TaskId(id),
            name: new.name,
            description: None,
            accounting_id: None,
            kind: new.kind,
            created_at: at,
            archived_at: archived.then_some(at),
        }
    }

    fn tasks() -> Vec<Task> {
        vec![
            task(1, "Software Development", false),
            task(2, "Code Review", false),
            task(3, "Meetings", false),
            task(4, "Old Migration", true),
            task(5, "Übergabe", false),
            task(6, "Development Ops", false),
        ]
    }

    #[test]
    fn matches_anywhere_ignoring_case_prefix_first() {
        let found = suggestions("dev", &tasks(), &[]);
        assert_eq!(found, ["Development Ops", "Software Development"]);
    }

    #[test]
    fn recent_tasks_come_first_within_a_rank() {
        let found = suggestions("e", &tasks(), &[TaskId(3), TaskId(2)]);
        assert_eq!(
            found[..2],
            ["Meetings".to_owned(), "Code Review".to_owned()]
        );
    }

    #[test]
    fn archived_tasks_are_not_offered() {
        assert!(suggestions("migr", &tasks(), &[]).is_empty());
    }

    #[test]
    fn non_ascii_names_match_case_insensitively() {
        assert_eq!(suggestions("üBER", &tasks(), &[]), ["Übergabe"]);
    }

    #[test]
    fn blank_input_or_the_full_name_offers_nothing() {
        assert!(suggestions("  ", &tasks(), &[]).is_empty());
        assert!(suggestions("meetings", &tasks(), &[]).is_empty());
    }

    #[test]
    fn at_most_five() {
        let many: Vec<Task> = (1..=9)
            .map(|i| task(i, &format!("Task {i}"), false))
            .collect();
        assert_eq!(suggestions("task", &many, &[]).len(), MAX_SUGGESTIONS);
    }
}
