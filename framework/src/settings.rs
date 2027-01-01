//! The settings file: what every app has, with the app's own settings under `[app]`.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Context, Result};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings<S: Default> {
    /// Name of the graphics card. Empty means automatic.
    pub gpu: String,
    /// Programs that count as a game besides Steam games, and programs that never do.
    pub games: Vec<String>,
    pub ignored: Vec<String>,
    /// Keys that differ from the app's own choice, by action. Empty means no key.
    pub hotkeys: BTreeMap<String, String>,
    pub app: S,
}

impl<S: Default + Serialize + DeserializeOwned> Settings<S> {
    /// A missing file means the defaults.
    pub fn load(path: &Path) -> Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).context("reading the settings"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("reading the settings: {e}")),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        write(path, toml::to_string(self).context("saving the settings")?.as_bytes()).context("saving the settings")
    }
}

/// Swaps the file in one go, so that the other process never reads half of it.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let new = path.with_extension("new");
    fs::write(&new, bytes)?;
    fs::rename(&new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Own {
        folders: Vec<String>,
        size: u32,
    }

    #[test]
    fn round_trip_and_bad_files() {
        let folder = std::env::temp_dir().join(format!("second-gpu-settings-{}", std::process::id()));
        let path = folder.join("settings.toml");
        assert_eq!(Settings::<Own>::load(&path), Ok(Settings::default()));
        let mut settings = Settings { gpu: "Intel(R) Arc(TM) A310".into(), app: Own { folders: vec![r"C:\a".into()], size: 3 }, ..Default::default() };
        settings.hotkeys.insert("scan".into(), "Alt+F9".into());
        settings.save(&path).unwrap();
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), Ok(settings));
        // Files from older and newer versions of an app.
        fs::write(&path, "gpu = 'x'\nnew = 1\n[app]\nsize = 9").unwrap();
        let settings = Settings::<Own>::load(&path).unwrap();
        assert_eq!((settings.gpu.as_str(), settings.app.size), ("x", 9));
        fs::write(&path, "gpu = [").unwrap();
        assert!(Settings::<Own>::load(&path).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
