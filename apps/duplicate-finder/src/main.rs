//! An example of an app on the framework: lists files that exist more than once. It never changes or deletes any.

#![windows_subsystem = "windows"]

mod hash;

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use second_gpu::{Action, App, Event, Info, Result, When, Window, Work, egui, system, widgets};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    folders: Vec<PathBuf>,
    /// Smaller files are left out.
    megabytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { folders: Vec::new(), megabytes: 1 }
    }
}

/// Files with the same content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Same {
    size: u64,
    paths: Vec<PathBuf>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Found {
    /// The most wasted space first.
    groups: Vec<Same>,
    wasted: u64,
    /// How many groups there are, because only the largest are kept.
    total: usize,
    searched: bool,
}

const SHOWN: usize = 200;

fn bytes(n: u64) -> String {
    match n {
        0..1_000_000 => format!("{} KB", n / 1000),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.1} GB", n as f64 / 1e9),
    }
}

/// Collects files by size. False if it was told to stop.
fn collect(folder: &Path, smallest: u64, out: &mut HashMap<u64, Vec<PathBuf>>, go_on: &dyn Fn() -> bool) -> bool {
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if !go_on() {
            return false;
        }
        // Folders without permission are skipped.
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(about) = entry.metadata() else { continue };
            // On Windows this is about a link itself, so links are neither files nor folders here.
            if system::is_hidden(&about) || system::is_online_only(&about) {
                continue;
            }
            if about.is_dir() {
                folders.push(entry.path());
            } else if about.is_file() && about.len() >= smallest {
                out.entry(about.len()).or_default().push(entry.path());
            }
        }
    }
    true
}

/// Groups files that have the same print. The largest waste comes first.
fn group(prints: HashMap<(u64, hash::Print), Vec<PathBuf>>) -> Found {
    let mut groups: Vec<Same> = prints.into_iter().filter(|(_, p)| p.len() > 1).map(|((size, _), paths)| Same { size, paths }).collect();
    let waste = |g: &Same| g.size * (g.paths.len() as u64 - 1);
    groups.iter_mut().for_each(|g| g.paths.sort());
    groups.sort_by(|a, b| waste(b).cmp(&waste(a)).then_with(|| a.paths.cmp(&b.paths)));
    let (wasted, total) = (groups.iter().map(waste).sum(), groups.len());
    groups.truncate(SHOWN);
    Found { groups, wasted, total, searched: true }
}

/// None if it was stopped.
fn search(work: &Work<DuplicateFinder>, hasher: &mut hash::Hasher) -> Result<Option<Found>> {
    let smallest = (work.settings.megabytes * 1_000_000).max(1);
    let mut sizes = HashMap::new();
    work.status("Looking for files");
    for folder in &work.settings.folders {
        if !collect(folder, smallest, &mut sizes, &|| !work.stopped()) {
            return Ok(None);
        }
    }
    // One folder can be inside another.
    sizes.values_mut().for_each(|paths| {
        paths.sort();
        paths.dedup();
    });
    // Only files of the same size can be the same.
    sizes.retain(|_, paths| paths.len() > 1);
    let total: u64 = sizes.iter().map(|(size, paths)| size * paths.len() as u64).sum();
    let (mut done, start) = (0u64, Instant::now());
    let mut prints: HashMap<_, Vec<PathBuf>> = HashMap::new();
    for (size, paths) in sizes {
        for path in paths {
            let print = hasher.file(&path, &mut |n| {
                done += n as u64;
                let speed = done as f64 / start.elapsed().as_secs_f64().max(0.001);
                work.status(format!("Comparing {} of {}, {}/s", bytes(done), bytes(total), bytes(speed as u64)));
                !work.stopped()
            })?;
            if work.stopped() {
                return Ok(None);
            }
            if let Some(print) = print {
                prints.entry((size, print)).or_default().push(path);
            }
        }
    }
    work.log(&format!("compared {} in {:.1} s", bytes(done), start.elapsed().as_secs_f64()));
    Ok(Some(group(prints)))
}

struct DuplicateFinder;

impl App for DuplicateFinder {
    const INFO: Info = second_gpu::info!();
    const WHEN: When = When::OutOfGame;
    const ACTIONS: &'static [Action] = &[Action::new("search", "Search now")];
    const SIZE: [f32; 2] = [620.0, 720.0];
    type Settings = Settings;
    type View = Found;

    fn work(work: &Work<Self>) -> Result<()> {
        system::background_thread();
        let gpu = work.gpu()?;
        let mut hasher = hash::Hasher::new(&gpu)?;
        // Show the last results again after a restart.
        let path = work.data_folder()?.join("found.json");
        let mut found: Found = fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        loop {
            work.publish(&found);
            work.status(match (work.settings.folders.is_empty(), found.searched) {
                (true, _) => "Add a folder to start".into(),
                (_, false) => format!("Ready on {}", gpu.name),
                (_, true) if found.total == 0 => "No duplicates found".into(),
                _ => format!("{} in {} groups of duplicates", bytes(found.wasted), found.total),
            });
            match work.wait(Duration::from_secs(3600)) {
                Event::Stop => return Ok(()),
                Event::Timeout | Event::Message(_) | Event::Settings => {}
                Event::Action(_) => match search(work, &mut hasher)? {
                    Some(new) => {
                        found = new;
                        let _ = fs::write(&path, serde_json::to_vec(&found).unwrap_or_default());
                    }
                    // Go on when the game closes.
                    None => work.again("search"),
                },
            }
        }
    }

    fn window(ui: &mut egui::Ui, window: &mut Window<Self>) {
        ui.strong("Folders to search");
        widgets::folders(ui, &mut window.settings.folders);
        widgets::choice(ui, "Leave out files smaller than", &mut window.settings.megabytes, &[(1, "1 MB"), (10, "10 MB"), (100, "100 MB")]);
        ui.add_enabled_ui(!window.settings.folders.is_empty(), |ui| window.action_button(ui, "search"));
    }

    fn results(ui: &mut egui::Ui, window: &mut Window<Self>) {
        if window.view.groups.is_empty() {
            return;
        }
        ui.separator();
        ui.strong("Duplicates");
        widgets::hint(ui, "Nothing is deleted. Click a file to see it in its folder.");
        for same in &window.view.groups {
            ui.label(format!("{} files of {}", same.paths.len(), bytes(same.size)));
            for path in &same.paths {
                let link = ui.add(egui::Label::new(egui::RichText::new(path.display().to_string()).weak()).truncate().sense(egui::Sense::click()));
                if link.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    system::show_in_folder(path);
                }
            }
        }
    }
}

fn main() {
    second_gpu::run::<DuplicateFinder>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn largest_waste_first() {
        let p = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        let found = group(HashMap::from([
            ((50, [1; 4]), p(&["d", "c"])),
            ((40, [2; 4]), p(&["a", "b", "e"])),
            ((900, [3; 4]), p(&["alone"])),
        ]));
        assert_eq!(found.groups, [Same { size: 40, paths: p(&["a", "b", "e"]) }, Same { size: 50, paths: p(&["c", "d"]) }]);
        assert_eq!((found.wasted, found.total), (130, 2));
    }
}
