use super::*;

fn profile(id: i64, name: &str, active: bool, attributes: &[(&str, &str)]) -> Accounting {
    Accounting {
        id: AccountingId(id),
        name: name.to_owned(),
        attributes: attributes
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        is_active: active,
        created_at: DateTime::<Utc>::UNIX_EPOCH,
    }
}

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn a_column_needs_a_new_name() {
    let columns = vec!["Cost Center".to_owned()];
    assert_eq!(added_column(&columns, "  "), Err(ColumnError::Empty));
    assert_eq!(
        added_column(&columns, "Cost Center"),
        Err(ColumnError::Exists)
    );
    assert_eq!(
        added_column(&columns, " Project ").unwrap(),
        ["Cost Center", "Project"]
    );
}

#[test]
fn saving_keeps_other_attributes_and_drops_empty_values() {
    let old = profile(
        1,
        "Apollo",
        true,
        &[("Cost Center", "CC-1"), ("Legacy", "x")],
    );
    let edited = edited_attributes(
        &old.attributes,
        &pairs(&[("Cost Center", "  "), ("Project", " APO-1 ")]),
    );
    assert_eq!(
        edited,
        profile(0, "", true, &[("Legacy", "x"), ("Project", "APO-1")]).attributes
    );
}

#[test]
fn the_table_lists_profiles_that_are_not_deleted_by_name() {
    let profiles = [
        profile(1, "zeus", true, &[("Project", "Z")]),
        profile(
            2,
            "Apollo",
            true,
            &[("Cost Center", "CC-100"), ("Project", "APO")],
        ),
        profile(3, "Gone", false, &[]),
    ];
    let columns = vec!["Cost Center".to_owned(), "Project".to_owned()];
    assert_eq!(
        rows(&profiles, &columns),
        [
            (
                AccountingId(2),
                vec!["Apollo".to_owned(), "CC-100".to_owned(), "APO".to_owned()]
            ),
            (
                AccountingId(1),
                vec!["zeus".to_owned(), String::new(), "Z".to_owned()]
            ),
        ]
    );
    assert_eq!(
        fields(None, &columns),
        pairs(&[("Cost Center", ""), ("Project", "")])
    );
}
