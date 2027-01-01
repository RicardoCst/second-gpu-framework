//! Folders, the log file, and other everyday Windows things.

use std::{
    fs,
    io::Write,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

use windows::{
    Win32::{
        System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
            SystemInformation::GetLocalTime,
            Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST},
        },
        UI::{
            Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, ShellExecuteW},
            WindowsAndMessaging::{GetForegroundWindow, SW_SHOWNORMAL},
        },
    },
    core::{HSTRING, w},
};

/// The folder that the program is in, with everything from the app's `files` folder.
pub fn program_folder() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

fn folder(variable: &str, app: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).unwrap_or_else(program_folder).join(app)
}

pub fn settings_path(app: &str) -> PathBuf {
    folder("APPDATA", app).join("settings.toml")
}

pub fn data_folder(app: &str) -> PathBuf {
    folder("LOCALAPPDATA", app)
}

pub(crate) fn state_path(app: &str) -> PathBuf {
    data_folder(app).join("state.json")
}

pub fn log(app: &str, line: &str) {
    let path = data_folder(app).join("log.txt");
    // Keep one old log instead of growing forever.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = fs::rename(&path, path.with_extension("old.txt"));
    }
    let _ = fs::create_dir_all(data_folder(app));
    if let Ok(mut file) = fs::File::options().append(true).create(true).open(path) {
        let t = unsafe { GetLocalTime() };
        let _ = writeln!(file, "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {line}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond);
    }
}

/// Opens a file or folder with the program that Windows uses for it.
pub fn open(path: &Path) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL) };
}

pub fn show_in_folder(path: &Path) {
    let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// Lets the user choose a folder. Blocks until they do, so in the window use [`crate::widgets::folder_button`].
pub fn pick_folder() -> Option<PathBuf> {
    let owner = unsafe { GetForegroundWindow() }.0 as isize;
    // The dialog gets its own thread, because the caller may use COM in another way.
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        dialog.Show(Some(windows::Win32::Foundation::HWND(owner as _))).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0 as _));
        path
    })
    .join()
    .ok()?
}

/// Files that OneDrive and others keep online. Reading one would download it.
pub fn is_online_only(about: &fs::Metadata) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    about.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// Hidden files and files that belong to Windows.
pub fn is_hidden(about: &fs::Metadata) -> bool {
    about.file_attributes() & 0x6 != 0
}

/// Lets other programs use the processor first. Call it at the start of heavy work.
pub fn background_thread() {
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST) };
}
