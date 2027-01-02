//! `cargo kit new MyApp` starts an app, `cargo kit pack my-app` makes its installer.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use second_gpu_build::{About, about, icon};

type Result<T> = std::result::Result<T, String>;

const HELP: &str = "cargo kit new <MyApp>    start a new app in apps/
cargo kit pack <my-app>  build it and make its installer in dist/
cargo kit pack <folder>  the same for an app that is kept elsewhere, in its own dist/";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn failed<'a>(what: &'a str, path: &'a Path) -> impl Fn(io::Error) -> String + 'a {
    move |e| format!("{what} {}: {e}", path.display())
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap()).and_then(|_| fs::write(path, bytes)).map_err(failed("writing", path))
}

/// `MyApp` as `my-app`.
fn package_name(name: &str) -> String {
    let mut out = String::new();
    let mut before = 'A';
    for c in name.chars() {
        if c.is_uppercase() && !before.is_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
        before = c;
    }
    out
}

/// A colour of its own for every name.
fn color(name: &str) -> String {
    const COLORS: [&str; 8] = ["4a90e2", "2fb67c", "e2a03f", "9b6be0", "e0568c", "35b5c4", "e2703f", "8bb83a"];
    COLORS[name.bytes().map(usize::from).sum::<usize>() % COLORS.len()].into()
}

fn new(root: &Path, name: &str) -> Result<PathBuf> {
    let good = name.starts_with(|c: char| c.is_ascii_uppercase()) && name.chars().all(|c| c.is_ascii_alphanumeric());
    if !good || ["App", "Settings", "View", "Work", "Window", "When", "Action", "Event", "Info", "Compute", "Result"].contains(&name) {
        return Err(format!("{name:?} can't be an app's name. Use letters and digits and start with a capital, like MyApp."));
    }
    let package = package_name(name);
    let folder = root.join("apps").join(&package);
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()));
    }
    let fill = |text: &str| text.replace("{name}", name).replace("{package}", &package).replace("{color}", &color(name));
    write(&folder.join("Cargo.toml"), fill(include_str!("../template/Cargo.toml.txt")))?;
    write(&folder.join("build.rs"), fill(include_str!("../template/build.rs.txt")))?;
    write(&folder.join("src/main.rs"), fill(include_str!("../template/main.rs.txt")))?;
    Ok(folder)
}

/// Every file in a folder, as paths from there, with `/`.
fn files(folder: &Path, inside: &str, out: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(folder).map_err(failed("reading", folder))? {
        let entry = entry.map_err(failed("reading", folder))?;
        let name = format!("{inside}{}", entry.file_name().to_string_lossy());
        if entry.path().is_dir() {
            files(&entry.path(), &format!("{name}/"), out)?;
        } else {
            out.push(name);
        }
    }
    out.sort();
    Ok(())
}

/// Text inside a quoted NSIS string.
fn quoted(text: &str) -> String {
    text.replace('$', "$$").replace('"', "$\\\"").replace(['\r', '\n'], " ")
}

/// The lines that install and remove exactly these files. Never a whole folder, because the user may keep things there.
fn installer_lists(from: &Path, files: &[String]) -> (String, String) {
    let (mut add, mut remove, mut folders) = (String::new(), String::new(), Vec::new());
    for file in files {
        let (folder, _) = file.rsplit_once('/').unwrap_or(("", file));
        let source = from.join(file).display().to_string();
        let inside = |path: &str| quoted(&path.replace('/', "\\"));
        add += &format!("SetOutPath \"$INSTDIR{}{}\"\nFile \"{}\"\n", if folder.is_empty() { "" } else { "\\" }, inside(folder), quoted(&source));
        remove += &format!("Delete \"$INSTDIR\\{}\"\n", inside(file));
        let mut folder = folder;
        while !folder.is_empty() {
            folders.push(folder.to_string());
            folder = folder.rsplit_once('/').map_or("", |f| f.0);
        }
    }
    // The deepest first, because only empty folders can go.
    folders.sort_by_key(|f| std::cmp::Reverse(f.matches('/').count()));
    folders.dedup();
    for folder in folders {
        remove += &format!("RMDir \"$INSTDIR\\{}\"\n", quoted(&folder.replace('/', "\\")));
    }
    (add, remove)
}

/// The lines that close versions from before the framework.
fn close_old(about: &About) -> String {
    about.old_windows.iter().map(|class| format!("  !insertmacro CloseWindow \"{class}\" \"\"\n")).collect()
}

/// The lines that take the place of the app under an earlier name: its choices are kept, and the rest goes. Its settings and
/// data stay, as only the app knows what to do with them.
fn replace_old(about: &About) -> (String, String) {
    let choices = about.old_names.iter().map(|n| format!("  !insertmacro OldChoices \"{n}\"\n")).collect();
    let remove = about.old_names.iter().map(|n| format!("  !insertmacro RemoveOld \"{n}\"\n")).collect();
    (choices, remove)
}

/// The lines that remove what the app itself wrote, apart from what every app has.
fn remove_data(about: &About) -> String {
    let places = about.data.iter().map(|e| ("$LOCALAPPDATA", e)).chain(about.old_settings.iter().map(|e| ("$APPDATA", e)));
    places
        .map(|(place, entry)| {
            let path = format!("{place}\\{}\\{}", about.name, entry.trim_end_matches('/').replace('/', "\\"));
            if entry.ends_with('/') { format!("    RMDir /r \"{path}\"\n") } else { format!("    Delete \"{path}\"\n") }
        })
        .collect()
}

fn run(command: &mut Command) -> Result<()> {
    let name = command.get_program().to_string_lossy().into_owned();
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{name} failed, {status}")),
        Err(e) => Err(format!("starting {name}: {e}")),
    }
}

fn nsis() -> Option<PathBuf> {
    let usual = [r"C:\Program Files (x86)\NSIS\makensis.exe", r"C:\Program Files\NSIS\makensis.exe"].map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let name = if cfg!(windows) { "makensis.exe" } else { "makensis" };
    std::env::split_paths(&path).map(|p| p.join(name)).chain(usual).find(|p| p.is_file())
}

/// Puts files in a zip: their names inside it, and where they are.
fn zip(target: &Path, files: &[(String, PathBuf)]) -> Result<()> {
    let file = fs::File::create(target).map_err(failed("writing", target))?;
    let mut zip = zip::ZipWriter::new(file);
    for (name, path) in files {
        let bytes = fs::read(path).map_err(failed("reading", path))?;
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(failed("writing", target))?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn pack(root: &Path, app: &str) -> Result<PathBuf> {
    let inside = root.join("apps").join(app);
    let outside = std::path::absolute(app).map_err(|e| e.to_string())?;
    // An app that is kept elsewhere builds in its own folder.
    let (folder, root) = if !app.contains(['/', '\\']) && inside.join("Cargo.toml").exists() { (inside, root) } else { (outside.clone(), outside.as_path()) };
    let about = about(&folder)?;
    let About { name, version, package, .. } = &about;
    let mut cargo = Command::new("cargo");
    cargo.current_dir(root).args(["build", "--release", "-p", package]);
    let mut built = root.join("target");
    if !cfg!(windows) {
        cargo.args(["--target", "x86_64-pc-windows-gnu"]);
        built.push("x86_64-pc-windows-gnu");
    }
    run(&mut cargo)?;
    // Gather everything the app needs in one new folder.
    let dist = root.join("dist");
    let staging = dist.join(package);
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(failed("emptying", &staging))?;
    }
    let copy = |from: &Path, to: &Path| fs::create_dir_all(to.parent().unwrap()).and_then(|_| fs::copy(from, to)).map_err(failed("copying", from));
    copy(&built.join("release").join(format!("{package}.exe")), &staging.join(format!("{name}.exe")))?;
    let extra = folder.join("files");
    if extra.exists() {
        let mut list = Vec::new();
        files(&extra, "", &mut list)?;
        for file in list {
            copy(&extra.join(&file), &staging.join(&file))?;
        }
    }
    let mut list = Vec::new();
    files(&staging, "", &mut list)?;
    let Some(nsis) = nsis() else {
        let target = dist.join(format!("{name}-{version}.zip"));
        let files: Vec<_> = list.iter().map(|f| (format!("{name}/{f}"), staging.join(f))).collect();
        zip(&target, &files)?;
        println!("NSIS is not installed, so this is a zip without an installer. Get it from https://nsis.sourceforge.io");
        return Ok(target);
    };
    let (add, remove) = installer_lists(&staging, &list);
    let script = dist.join(format!("{package}.nsi"));
    let setup = dist.join(format!("{name}-Setup.exe"));
    let ico = dist.join(format!("{package}.ico"));
    write(&ico, icon(&about)?)?;
    let (choices, replace) = replace_old(&about);
    let text = include_str!("installer.nsi")
        .replace("@NAME@", name)
        .replace("@ABOUT@", &quoted(&about.about))
        .replace("@VERSION@", version)
        .replace("@OLD@", &close_old(&about))
        .replace("@REPLACE@", &replace)
        .replace("@CHOICES@", &choices)
        .replace("@DATA@", &remove_data(&about))
        .replace("@OUT@", &quoted(&setup.display().to_string()))
        .replace("@ICON@", &quoted(&ico.display().to_string()))
        .replace("@ADD@", &add)
        .replace("@REMOVE@", &remove);
    // NSIS recognizes UTF-8 by this mark.
    write(&script, format!("\u{feff}{text}"))?;
    // A warning is always a mistake here, like a misspelled variable in a path to delete.
    let options = if cfg!(windows) { ["/V2", "/WX"] } else { ["-V2", "-WX"] };
    run(Command::new(nsis).args(options).arg(&script))?;
    // The Claude app and some mail programs refuse to pass on a bare .exe.
    let target = dist.join(format!("{name}-Setup-{version}.zip"));
    zip(&target, &[(format!("{name}-Setup.exe"), setup)])?;
    Ok(target)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments[..] {
        ["new", name] => new(&root(), name).map(|f| format!("Made {}. Try it with: cargo run -p {}", f.display(), package_name(name))),
        ["pack", app] => pack(&root(), app).map(|f| format!("Made {}", f.display())),
        _ => Err(HELP.into()),
    };
    match result {
        Ok(text) => println!("{text}"),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(package_name("MyApp"), "my-app");
        assert_eq!(package_name("OCR"), "ocr");
        assert_eq!(package_name("Mp4Tool2"), "mp4-tool2");
        let root = std::env::temp_dir().join(format!("second-gpu-kit-{}", std::process::id()));
        for bad in ["", "my-app", "../Up", "App", "myApp", "My App"] {
            assert!(new(&root, bad).is_err(), "{bad}");
        }
        let folder = new(&root, "MyApp").unwrap();
        assert!(new(&root, "MyApp").is_err(), "it must never overwrite an app");
        let about = about(&folder).unwrap();
        assert_eq!((about.name.as_str(), about.package.as_str()), ("MyApp", "my-app"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removes_only_the_apps_own_data() {
        let folder = std::env::temp_dir().join(format!("second-gpu-about-{}", std::process::id()));
        let read = |line: &str| {
            let text = format!("[package]\nname = 'my-app'\nversion = '1.0.0'\n[package.metadata.app]\nname = 'MyApp'\nabout = 'x'\ncolor = 'ffffff'\n{line}");
            write(&folder.join("Cargo.toml"), text).unwrap();
            about(&folder)
        };
        let about = read("data = ['index.bin', 'models/']\nold_settings = ['config.toml']\nold_windows = ['MyApp.Tray']").unwrap();
        let lines = remove_data(&about);
        let lines: Vec<&str> = lines.lines().map(str::trim).collect();
        assert_eq!(lines, [r#"Delete "$LOCALAPPDATA\MyApp\index.bin""#, r#"RMDir /r "$LOCALAPPDATA\MyApp\models""#, r#"Delete "$APPDATA\MyApp\config.toml""#]);
        let about = read("old_names = ['MyOldApp']").unwrap();
        assert_eq!(replace_old(&about), ("  !insertmacro OldChoices \"MyOldApp\"\n".into(), "  !insertmacro RemoveOld \"MyOldApp\"\n".into()));
        assert!(read("old_names = ['My App']").is_err());
        assert!(read("old_names = ['MyApp']").is_err());
        for bad in ["", "/", ".", "..", "../x", "a/../../b/", "C:/x/", "*", "a//", "$DESKTOP/", ". ./", "x\\\\y"] {
            assert!(read(&format!("data = [\"{bad}\"]")).is_err(), "{bad}");
        }
        assert!(read("data = 'index.bin'").is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn installs_and_removes_the_same_files() {
        let list = ["MyApp.exe", "models/small/a.onnx", "models/b $1.onnx"].map(String::from);
        let (add, remove) = installer_lists(Path::new("x"), &list);
        assert_eq!(add.matches("File ").count(), 3);
        let lines: Vec<&str> = remove.lines().collect();
        assert_eq!(
            lines,
            [
                "Delete \"$INSTDIR\\MyApp.exe\"",
                "Delete \"$INSTDIR\\models\\small\\a.onnx\"",
                "Delete \"$INSTDIR\\models\\b $$1.onnx\"",
                "RMDir \"$INSTDIR\\models\\small\"",
                "RMDir \"$INSTDIR\\models\"",
            ]
        );
    }
}
