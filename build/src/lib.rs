//! Reads an app's name and colour from its `Cargo.toml`, and puts its icon in the program.
//!
//! ```toml
//! [package.metadata.app]
//! name = "MyApp"
//! about = "What it does, in one line"
//! color = "4a90e2"
//! icon = "icon.png"                     # optional, square; otherwise a ring in the colour
//! # Only for apps that are older than the framework, or keep files outside `Work::data_folder`:
//! old_names = ["MyOldApp"]               # earlier names, which the installer replaces; the app itself moves its data
//! old_windows = ["MyApp.Tray"]            # window classes of older versions, closed by the app and the installer
//! data = ["index.bin", "models/"]         # in %LOCALAPPDATA%\MyApp, removed with the settings; "/" is a folder
//! old_settings = ["config.toml"]          # the same in %APPDATA%\MyApp
//! ```

use std::{fs, path::{Path, PathBuf}};

#[path = "../../framework/src/picture.rs"]
mod picture;

#[derive(Clone, Debug)]
pub struct About {
    pub name: String,
    pub about: String,
    pub color: String,
    /// The app's own picture.
    pub icon: Option<PathBuf>,
    pub version: String,
    pub old_windows: Vec<String>,
    /// What the app was called before.
    pub old_names: Vec<String>,
    pub data: Vec<String>,
    pub old_settings: Vec<String>,
    /// Of the program file, without `.exe`.
    pub package: String,
}

/// Reads `Cargo.toml` in an app's folder.
pub fn about(folder: &Path) -> Result<About, String> {
    let path = folder.join("Cargo.toml");
    let text = fs::read_to_string(&path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    let file: toml::Table = text.parse().map_err(|e| format!("reading {}: {e}", path.display()))?;
    let package = &file["package"];
    let own = |key: &str| {
        let value = package.get("metadata").and_then(|m| m.get("app")).and_then(|a| a.get(key)).and_then(|v| v.as_str());
        value.map(str::to_string).ok_or(format!("{} needs {key} under [package.metadata.app]", path.display()))
    };
    let standard = |key: &str| package.get(key).and_then(|v| v.as_str()).map(str::to_string).ok_or(format!("{} needs {key} under [package]", path.display()));
    let icon = match package.get("metadata").and_then(|m| m.get("app")).and_then(|a| a.get("icon")) {
        Some(file) => Some(folder.join(file.as_str().ok_or(format!("icon in {} must be a file name", path.display()))?)),
        None => None,
    };
    let list = |key: &str| -> Result<Vec<String>, String> {
        let Some(value) = package.get("metadata").and_then(|m| m.get("app")).and_then(|a| a.get(key)) else { return Ok(Vec::new()) };
        let texts = value.as_array().and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<_>>>());
        texts.ok_or(format!("{key} in {} must be a list of texts", path.display()))
    };
    let (data, old_settings, old_windows, old_names) = (list("data")?, list("old_settings")?, list("old_windows")?, list("old_names")?);
    for entry in data.iter().chain(&old_settings) {
        // These are deleted, so they can't be allowed to point anywhere else.
        let parts = entry.strip_suffix('/').unwrap_or(entry).split('/');
        if parts.into_iter().any(|p| p.trim_matches(['.', ' ']).is_empty() || p.contains(['\\', ':', '*', '?', '"', '$'])) {
            return Err(format!("{entry:?} in {} is not a plain file or folder name", path.display()));
        }
    }
    if let Some(bad) = old_windows.iter().find(|c| c.is_empty() || c.contains([',', '"', '$'])) {
        return Err(format!("{bad:?} in {} can't be a window class", path.display()));
    }
    let name = own("name")?;
    // It becomes a folder, a registry key and part of the installer script.
    if let Some(bad) = old_names.iter().chain([&name]).find(|n| n.is_empty() || !n.chars().all(|c| c.is_ascii_alphanumeric())) {
        return Err(format!("the app name {bad:?} can only have letters and digits"));
    }
    if old_names.contains(&name) {
        return Err(format!("{name} can't be an old name of itself"));
    }
    Ok(About { name, about: own("about")?, color: own("color")?, icon, old_windows, old_names, data, old_settings, version: standard("version")?, package: standard("name")? })
}

/// The app's picture at some sizes, as RGBA.
fn pictures(about: &About, sizes: &[u32]) -> Result<Vec<Vec<u8>>, String> {
    let Some(path) = &about.icon else {
        return Ok(sizes.iter().map(|s| picture::draw(*s, [130; 3], picture::color(&about.color))).collect());
    };
    let picture = image::open(path).map_err(|e| format!("reading {}: {e}", path.display()))?;
    if picture.width() != picture.height() {
        return Err(format!("{} must be square", path.display()));
    }
    Ok(sizes.iter().map(|s| picture.resize_exact(*s, *s, image::imageops::FilterType::Lanczos3).to_rgba8().into_raw()).collect())
}

/// The app's icon as an .ico file.
pub fn icon(about: &About) -> Result<Vec<u8>, String> {
    const SIZES: [u32; 5] = [16, 32, 48, 64, 256];
    let mut head = vec![0, 0, 1, 0, SIZES.len() as u8, 0];
    let mut body = Vec::new();
    for (size, pixels) in SIZES.into_iter().zip(pictures(about, &SIZES)?) {
        // The mask is empty, because the pixels have their own transparency. Its rows are multiples of 4 bytes.
        let mask = (size.div_ceil(32) * 4 * size) as usize;
        let start = 6 + 16 * SIZES.len() + body.len();
        head.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        head.extend((40 + pixels.len() as u32 + mask as u32).to_le_bytes());
        head.extend((start as u32).to_le_bytes());
        for n in [40, size, size * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            body.extend(n.to_le_bytes());
        }
        for row in pixels.chunks((size * 4) as usize).rev() {
            row.chunks(4).for_each(|p| body.extend([p[2], p[1], p[0], p[3]]));
        }
        body.resize(body.len() + mask, 0);
    }
    head.extend(body);
    Ok(head)
}

/// Call this from the app's `build.rs`.
pub fn app() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    let about = about(Path::new(".")).unwrap_or_else(|e| panic!("{e}"));
    println!("cargo:rustc-env=SECOND_GPU_NAME={}", about.name);
    println!("cargo:rustc-env=SECOND_GPU_COLOR={}", about.color);
    println!("cargo:rustc-env=SECOND_GPU_OLD_WINDOWS={}", about.old_windows.join(","));
    if let Some(path) = &about.icon {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let window = pictures(&about, &[64]).unwrap_or_else(|e| panic!("{e}")).remove(0);
    fs::write(out.join("icon.rgba"), window).expect("writing the icon");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let path = out.join("app.ico");
        fs::write(&path, icon(&about).unwrap_or_else(|e| panic!("{e}"))).expect("writing the icon");
        winresource::WindowsResource::new()
            .set_icon(path.to_str().unwrap())
            .set("ProductName", &about.name)
            .set("FileDescription", &about.name)
            .compile()
            .expect("adding the icon");
    }
}
