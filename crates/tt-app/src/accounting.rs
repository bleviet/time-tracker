//! The accounting window: profiles with a name and one value per attribute column, the
//! columns themselves (`accounting_columns` in the preferences), and soft delete: a deleted
//! profile keeps its row, so tasks keep their link, and the reports stop booking to it.
//!
//! Saving keeps a profile's attributes outside the current columns and drops empty values,
//! so a value never typed and a value cleared are the same to the reports, which merge
//! profiles by name and attributes.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use slint::language::TableColumn;
use slint::{
    CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem,
    VecModel,
};
use tt_core::i18n::{tr, tr_args};
use tt_core::model::{Accounting, AccountingId, NewAccounting};

use crate::commands::Command;
use crate::forms::{self, Question};
use crate::shell::{App, Msg as AppMsg, post};
use crate::{AccountingWindow, ProfileField, apply_lang, apply_look};

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Chosen(usize),
    New,
    Save,
    Delete,
    DeleteConfirmed(AccountingId),
    AddColumn,
    RemoveColumn,
    RemoveColumnConfirmed(String),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Editing {
    Nothing,
    New,
    Profile(AccountingId),
}

/// Why a column cannot be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnError {
    Empty,
    Exists,
}

/// The columns with `name` added at the end.
pub fn added_column(columns: &[String], name: &str) -> Result<Vec<String>, ColumnError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ColumnError::Empty);
    }
    if columns.iter().any(|c| c == name) {
        return Err(ColumnError::Exists);
    }
    let mut columns = columns.to_vec();
    columns.push(name.to_owned());
    Ok(columns)
}

/// `attributes` with the edited `(column, value)` pairs: values trimmed, empty ones removed,
/// attributes of other columns kept.
pub fn edited_attributes(
    attributes: &BTreeMap<String, String>,
    fields: &[(String, String)],
) -> BTreeMap<String, String> {
    let mut edited = attributes.clone();
    for (column, value) in fields {
        let value = value.trim();
        if value.is_empty() {
            edited.remove(column);
        } else {
            edited.insert(column.clone(), value.to_owned());
        }
    }
    edited
}

/// The fields of `profile` (or of a new one) for each column.
pub fn fields(profile: Option<&Accounting>, columns: &[String]) -> Vec<(String, String)> {
    columns
        .iter()
        .map(|c| {
            let value = profile
                .and_then(|p| p.attributes.get(c))
                .cloned()
                .unwrap_or_default();
            (c.clone(), value)
        })
        .collect()
}

/// The table: profiles that are not deleted, by name, with a value per column.
pub fn rows(accountings: &[Accounting], columns: &[String]) -> Vec<(AccountingId, Vec<String>)> {
    let mut active: Vec<&Accounting> = accountings.iter().filter(|a| a.is_active).collect();
    active.sort_by_key(|a| (a.name.to_lowercase(), a.id));
    active
        .into_iter()
        .map(|a| {
            let mut cells = vec![a.name.clone()];
            cells.extend(fields(Some(a), columns).into_iter().map(|(_, v)| v));
            (a.id, cells)
        })
        .collect()
}

pub struct AccountingPanel {
    pub window: AccountingWindow,
    listed: Vec<AccountingId>,
    editing: Editing,
}

impl App {
    pub(crate) fn open_accounting(&mut self) {
        if self.forms.accounting.is_none() {
            let window = match AccountingWindow::new() {
                Ok(window) => window,
                Err(e) => return self.show_error(&e.to_string()),
            };
            wire(&window);
            self.forms.accounting = Some(AccountingPanel {
                window,
                listed: Vec::new(),
                editing: Editing::Nothing,
            });
        }
        let (look, lang) = (self.look, self.lang);
        if let Some(panel) = &self.forms.accounting {
            apply_look!(panel.window, look);
            apply_lang!(panel.window, lang);
            panel.window.set_new_column(SharedString::new());
        }
        self.edit_profile(Editing::Nothing);
        self.refresh_accounting();
        if let Some(panel) = &self.forms.accounting {
            let w = &panel.window;
            forms::show(w.window(), w.get_natural_width(), w.get_natural_height());
        }
    }

    pub(crate) fn accounting_msg(&mut self, msg: Msg, now: DateTime<Utc>) {
        let Some(panel) = &self.forms.accounting else {
            return;
        };
        let lang = self.lang;
        match msg {
            Msg::Chosen(row) => {
                if let Some(id) = panel.listed.get(row) {
                    self.edit_profile(Editing::Profile(*id));
                }
            }
            Msg::New => {
                self.edit_profile(Editing::New);
                if let Some(panel) = &self.forms.accounting {
                    panel.window.set_current_row(-1);
                    panel.window.invoke_focus_name();
                }
            }
            Msg::Save => self.save_profile(now),
            Msg::Delete => {
                let Editing::Profile(id) = panel.editing else {
                    return;
                };
                let name = panel.window.get_name();
                let question = Question::yes_no(
                    lang,
                    tr(lang, "acc_mgmt.confirm_del_title"),
                    tr_args(lang, "acc_mgmt.confirm_del_msg", &[("name", &name)]),
                    AppMsg::Accounting(Msg::DeleteConfirmed(id)),
                );
                self.forms.confirm.ask(self.look, question);
            }
            Msg::DeleteConfirmed(id) => {
                if let Err(e) = self.store.accountings().delete(id) {
                    let text = tr_args(lang, "acc_mgmt.delete_error", &[("error", &e)]);
                    return self.show_error(&text);
                }
                self.edit_profile(Editing::Nothing);
                self.refresh_forms();
            }
            Msg::AddColumn => {
                let typed = panel.window.get_new_column();
                match added_column(&self.prefs.accounting_columns, &typed) {
                    Ok(columns) => {
                        panel.window.set_new_column(SharedString::new());
                        self.set_columns(columns);
                    }
                    Err(ColumnError::Empty) => {}
                    Err(ColumnError::Exists) => panel
                        .window
                        .set_error(tr(lang, "acc_settings.error_exists").into()),
                }
            }
            Msg::RemoveColumn => {
                let index = panel.window.get_column_index();
                let Some(column) = usize::try_from(index)
                    .ok()
                    .and_then(|i| self.prefs.accounting_columns.get(i))
                    .cloned()
                else {
                    return;
                };
                let question = Question::yes_no(
                    lang,
                    tr(lang, "acc_mgmt.remove_property_title"),
                    tr_args(lang, "acc_mgmt.confirm_remove_column", &[("name", &column)]),
                    AppMsg::Accounting(Msg::RemoveColumnConfirmed(column)),
                );
                self.forms.confirm.ask(self.look, question);
            }
            Msg::RemoveColumnConfirmed(column) => {
                let mut columns = self.prefs.accounting_columns.clone();
                columns.retain(|c| *c != column);
                self.set_columns(columns);
            }
            Msg::Close => {
                let _ = panel.window.hide();
            }
        }
    }

    fn set_columns(&mut self, columns: Vec<String>) {
        self.prefs.accounting_columns = columns;
        self.save_prefs();
        let editing = self
            .forms
            .accounting
            .as_ref()
            .map_or(Editing::Nothing, |p| p.editing);
        self.refresh_accounting();
        self.edit_profile(editing);
    }

    fn save_profile(&mut self, now: DateTime<Utc>) {
        let Some(panel) = &self.forms.accounting else {
            return;
        };
        let window = &panel.window;
        let lang = self.lang;
        let name = window.get_name().trim().to_owned();
        if name.is_empty() {
            return window.set_error(tr(lang, "acc_edit.error_name_req").into());
        }
        let typed: Vec<(String, String)> = window
            .get_fields()
            .iter()
            .map(|f| (f.column.to_string(), f.value.to_string()))
            .collect();
        let result = match panel.editing {
            Editing::Nothing => return,
            Editing::New => self
                .store
                .accountings()
                .create(&NewAccounting {
                    name,
                    attributes: edited_attributes(&BTreeMap::new(), &typed),
                    created_at: now,
                })
                .map(|a| a.id)
                .map_err(|e| tr_args(lang, "acc_mgmt.create_error", &[("error", &e)])),
            Editing::Profile(id) => match self.store.accountings().get(id) {
                Ok(Some(profile)) => {
                    let updated = Accounting {
                        name,
                        attributes: edited_attributes(&profile.attributes, &typed),
                        ..profile
                    };
                    self.store
                        .accountings()
                        .update(&updated)
                        .map(|()| id)
                        .map_err(|e| tr_args(lang, "acc_mgmt.update_error", &[("error", &e)]))
                }
                Ok(None) => return,
                Err(e) => Err(tr_args(lang, "acc_mgmt.update_error", &[("error", &e)])),
            },
        };
        match result {
            Ok(id) => {
                self.refresh_forms();
                self.edit_profile(Editing::Profile(id));
            }
            Err(text) => self.show_error(&text),
        }
    }

    fn edit_profile(&mut self, editing: Editing) {
        let profile = match editing {
            Editing::Profile(id) => self.store.accountings().get(id).ok().flatten(),
            _ => None,
        };
        let columns = self.prefs.accounting_columns.clone();
        let Some(panel) = &mut self.forms.accounting else {
            return;
        };
        let window = &panel.window;
        window.set_name(
            profile
                .as_ref()
                .map(|p| p.name.as_str())
                .unwrap_or_default()
                .into(),
        );
        let shown: Vec<ProfileField> = fields(profile.as_ref(), &columns)
            .into_iter()
            .map(|(column, value)| ProfileField {
                column: column.into(),
                value: value.into(),
            })
            .collect();
        window.set_fields(ModelRc::new(VecModel::from(shown)));
        window.set_editing(editing != Editing::Nothing);
        window.set_is_new(editing == Editing::New);
        window.set_error(SharedString::new());
        panel.editing = editing;
        if let Editing::Profile(id) = editing {
            let row = panel.listed.iter().position(|p| *p == id);
            window.set_current_row(row.map_or(-1, |r| r as i32));
        }
    }

    /// The table and the column list.
    pub(crate) fn refresh_accounting(&mut self) {
        let accountings = self.store.accountings().all().unwrap_or_default();
        let columns = self.prefs.accounting_columns.clone();
        let lang = self.lang;
        let Some(panel) = &mut self.forms.accounting else {
            return;
        };
        let window = &panel.window;
        let headers: Vec<TableColumn> =
            std::iter::once(tr(lang, "acc_mgmt.header_name").to_owned())
                .chain(columns.iter().cloned())
                .map(|title| {
                    let mut column = TableColumn::default();
                    column.title = title.into();
                    column.horizontal_stretch = 1.0;
                    column
                })
                .collect();
        window.set_columns(ModelRc::new(VecModel::from(headers)));
        let shown = rows(&accountings, &columns);
        panel.listed = shown.iter().map(|(id, _)| *id).collect();
        let table: Vec<ModelRc<StandardListViewItem>> = shown
            .iter()
            .map(|(_, cells)| {
                let items: Vec<StandardListViewItem> = cells
                    .iter()
                    .map(|c| StandardListViewItem::from(c.as_str()))
                    .collect();
                ModelRc::new(VecModel::from(items))
            })
            .collect();
        window.set_rows(ModelRc::new(VecModel::from(table)));
        let names: Vec<SharedString> = columns.iter().map(SharedString::from).collect();
        window.set_column_names(ModelRc::new(VecModel::from(names)));
        window.set_column_index(0);
        let row = match panel.editing {
            Editing::Profile(id) => panel.listed.iter().position(|p| *p == id),
            _ => None,
        };
        window.set_current_row(row.map_or(-1, |r| r as i32));
    }
}

fn wire(window: &AccountingWindow) {
    window.on_row_chosen(|row| {
        if let Ok(row) = usize::try_from(row) {
            post(AppMsg::Accounting(Msg::Chosen(row)));
        }
    });
    window.on_new_profile(|| post(AppMsg::Accounting(Msg::New)));
    window.on_save(|| post(AppMsg::Accounting(Msg::Save)));
    window.on_delete(|| post(AppMsg::Accounting(Msg::Delete)));
    window.on_add_column(|| post(AppMsg::Accounting(Msg::AddColumn)));
    window.on_remove_column(|| post(AppMsg::Accounting(Msg::RemoveColumn)));
    window.on_close_window(|| post(AppMsg::Accounting(Msg::Close)));
    window.on_show_timer(|| post(AppMsg::Command(Command::ShowTimer)));
    window
        .window()
        .on_close_requested(|| CloseRequestResponse::HideWindow);
}

#[cfg(test)]
mod tests;
