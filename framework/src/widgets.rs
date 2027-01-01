//! Parts for the window, so that all apps look alike.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};

use eframe::egui::{Align, Color32, ComboBox, Label, Layout, RichText, Ui};

use crate::system;

pub const ERROR: Color32 = Color32::from_rgb(230, 100, 90);

/// A label on the left with something on the right.
pub fn row(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), content);
    });
}

/// A row to choose one of a few values.
pub fn choice<T: PartialEq + Clone>(ui: &mut Ui, label: &str, value: &mut T, choices: &[(T, &str)]) {
    row(ui, label, |ui| {
        let shown = choices.iter().find(|c| c.0 == *value).map_or("Custom", |c| c.1);
        ComboBox::from_id_salt(label).width(230.0).selected_text(shown).show_ui(ui, |ui| {
            for (choice, text) in choices {
                ui.selectable_value(value, choice.clone(), *text);
            }
        });
    });
}

pub fn toggle(ui: &mut Ui, label: &str, value: &mut bool) {
    row(ui, label, |ui| {
        ui.checkbox(value, "");
    });
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak());
}

/// A list with a button to remove each line. `show` gives the text.
pub fn list<T>(ui: &mut Ui, items: &mut Vec<T>, show: impl Fn(&T) -> String) {
    let mut gone = None;
    for (i, item) in items.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Remove").clicked() {
                    gone = Some(i);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(Label::new(show(item)).truncate());
                });
            });
        });
    }
    if let Some(i) = gone {
        items.remove(i);
    }
}

type Slot = Arc<Mutex<Option<PathBuf>>>;

/// A button that lets the user choose a folder. Returns it once, when they have.
pub fn folder_button(ui: &mut Ui, label: &str) -> Option<PathBuf> {
    let id = ui.scope_id().with(("folder", label));
    let slot: Slot = ui.data_mut(|d| d.get_temp_mut_or_default::<Slot>(id).clone());
    if ui.button(label).clicked() {
        let (slot, context) = (slot.clone(), ui.ctx().clone());
        // The dialog must not hold up the window.
        thread::spawn(move || {
            let picked = system::pick_folder();
            *slot.lock().unwrap() = picked;
            context.request_repaint();
        });
    }
    slot.lock().unwrap().take()
}

/// A list of folders that the user can add to.
pub fn folders(ui: &mut Ui, folders: &mut Vec<PathBuf>) {
    list(ui, folders, |f| f.display().to_string());
    if let Some(folder) = folder_button(ui, "Add a folder")
        && !folders.contains(&folder)
    {
        folders.push(folder);
    }
}
