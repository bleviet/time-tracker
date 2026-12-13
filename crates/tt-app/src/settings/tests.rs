use super::*;

/// Every field the dialog shows away from its default, and the hidden ones set too.
fn changed() -> Preferences {
    Preferences {
        german_state: State::NW,
        respect_holidays: false,
        respect_weekends: false,
        accounting_columns: vec!["Cost Center".to_owned()],
        auto_pause_on_lock: false,
        ask_on_unlock: false,
        auto_pause_threshold_minutes: 12,
        unlock_default: UnlockDefault::Work,
        default_report_template: "x.txt".to_owned(),
        reports_directory: Some(PathBuf::from("/reports")),
        show_seconds_in_tray: false,
        minimize_to_tray: false,
        start_with_windows: true,
        theme: Theme::Dark,
        font_scale: FontScale::try_from(1.3).unwrap(),
        language: LanguagePref::De,
        work_hours_per_day: 7.8,
        enable_german_compliance: true,
        check_breaks: true,
        check_rest_periods: true,
        max_daily_hours: 9.5,
        backup_enabled: true,
        backup_frequency_days: 14,
        backup_time: NaiveTime::from_hms_opt(17, 45, 0).unwrap(),
        backup_directory: Some(PathBuf::from("/backups")),
        backup_retention_count: 3,
        last_backup_date: NaiveDate::from_ymd_opt(2026, 10, 30),
    }
}

#[test]
fn every_field_reads_back_what_the_dialog_showed() {
    for lang in Lang::ALL {
        for prefs in [changed(), Preferences::default()] {
            let form = form_of(&prefs, prefs.start_with_windows, lang);
            assert_eq!(prefs_of(&form, &prefs), Ok(prefs.clone()), "{lang:?}");
        }
    }
}

#[test]
fn the_dialog_changes_the_shown_fields_and_keeps_the_others() {
    let base = changed();
    let mut form = form_of(&Preferences::default(), false, Lang::En);
    form.state = State::ALL.iter().position(|s| *s == State::SN).unwrap() as i32;
    form.work_hours = "6,5".into();
    let prefs = prefs_of(&form, &base).unwrap();
    assert_eq!(prefs.german_state, State::SN);
    assert_eq!(prefs.work_hours_per_day, 6.5);
    assert_eq!(prefs.theme, Theme::Auto);
    assert!(!prefs.start_with_windows);
    assert_eq!(
        prefs.reports_directory, None,
        "an empty folder is the default"
    );
    // Not in the dialog.
    assert_eq!(prefs.accounting_columns, base.accounting_columns);
    assert_eq!(prefs.default_report_template, base.default_report_template);
    assert_eq!(prefs.last_backup_date, base.last_backup_date);
}

#[test]
fn a_stored_frequency_outside_the_list_is_offered_and_kept() {
    let prefs = Preferences {
        backup_frequency_days: 2,
        ..Preferences::default()
    };
    assert_eq!(frequencies(2), [1, 2, 3, 7, 14, 30]);
    assert_eq!(frequencies(7), FREQUENCIES);
    let form = form_of(&prefs, false, Lang::De);
    assert_eq!(form.backup_frequency, 1);
    assert_eq!(prefs_of(&form, &prefs).unwrap().backup_frequency_days, 2);
    assert_eq!(frequency_label(2, Lang::De), "Alle 2 Tage");
    assert_eq!(frequency_label(7, Lang::En), "Weekly");
}

#[test]
fn hours_use_the_languages_decimal_separator_and_stay_in_a_day() {
    let prefs = Preferences {
        work_hours_per_day: 7.5,
        max_daily_hours: 10.0,
        ..Preferences::default()
    };
    let form = form_of(&prefs, false, Lang::De);
    assert_eq!(
        (form.work_hours.as_str(), form.max_hours.as_str()),
        ("7,5", "10")
    );
    assert_eq!(hours_text(7.8, Lang::En), "7.8");
    assert_eq!(parse_hours(" 7,5 "), Some(7.5));
    assert_eq!(parse_hours("24"), Some(24.0));
    for bad in ["", "abc", "0", "-1", "24.5"] {
        assert_eq!(parse_hours(bad), None, "{bad:?}");
    }
    let mut form = form_of(&prefs, false, Lang::En);
    form.work_hours = "x".into();
    assert_eq!(prefs_of(&form, &prefs), Err(Invalid::WorkHours));
    form.work_hours = "8".into();
    form.max_hours = "25".into();
    assert_eq!(prefs_of(&form, &prefs), Err(Invalid::MaxHours));
}

#[test]
fn the_limit_switch_names_the_daily_maximum() {
    assert_eq!(
        compliance_label("9.5", Lang::En),
        "Warn when working time exceeds 9.5 h a day"
    );
    assert_eq!(
        compliance_label("9,50", Lang::De),
        "Warnen, wenn die Arbeitszeit 9,5 Std. am Tag überschreitet"
    );
    assert!(compliance_label("12", Lang::En).contains("12 h"));
}

#[test]
fn states_read_in_both_languages() {
    assert_eq!(state_label(State::BY, Lang::De), "Bayern (BY)");
    assert_eq!(state_label(State::BY, Lang::En), "Bavaria (BY)");
    assert_eq!(state_label(State::NW, Lang::De), "Nordrhein-Westfalen (NW)");
    let mut labels: Vec<String> = State::ALL
        .iter()
        .map(|s| state_label(*s, Lang::En))
        .collect();
    labels.dedup();
    assert_eq!(labels.len(), 16);
}

#[test]
fn the_last_backup_reads_as_a_date_or_never() {
    let date = NaiveDate::from_ymd_opt(2026, 10, 30);
    assert_eq!(last_backup_text(date, Lang::En), "Last backup: 2026-10-30");
    assert_eq!(
        last_backup_text(date, Lang::De),
        "Letzte Sicherung: 30.10.2026"
    );
    assert_eq!(last_backup_text(None, Lang::En), "Last backup: Never");
}

#[test]
fn the_font_size_is_a_percentage() {
    let prefs = Preferences {
        font_scale: FontScale::try_from(1.3).unwrap(),
        ..Preferences::default()
    };
    let mut form = form_of(&prefs, false, Lang::En);
    assert_eq!(form.font_percent, 130);
    form.font_percent = 50;
    assert_eq!(prefs_of(&form, &prefs).unwrap().font_scale.get(), 0.5);
}
