//! Finds out whether a game is running, by looking at windows and program paths only.

use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT},
        System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
        UI::WindowsAndMessaging::{EnumWindows, GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible},
    },
    core::{BOOL, PWSTR},
};

use crate::games::{self, Game};

fn owner(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn path_of(pid: u32) -> Option<String> {
    // The weakest right there is: it only allows asking for the program's name.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut text = [0u16; 1024];
        let mut len = text.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&text[..len as usize]))
    }
}

pub fn is_open(game: &Game) -> bool {
    let window = HWND(game.window as _);
    unsafe { IsWindow(Some(window)).as_bool() && owner(window) == game.pid }
}

fn game_at(window: HWND, extra: &[String], ignored: &[String]) -> Option<Game> {
    let pid = owner(window);
    let path = path_of(pid)?;
    let name = games::name(&path, extra, ignored)?;
    // Launchers and splash screens are smaller than any game people play. A minimized game has no size.
    let mut area = RECT::default();
    unsafe { GetClientRect(window, &mut area) }.ok()?;
    let small = area.right < 640 || area.bottom < 480;
    if small && !unsafe { IsIconic(window) }.as_bool() {
        return None;
    }
    Some(Game { window: window.0 as isize, pid, path, name })
}

/// The game in front, if the window in front is one.
pub fn in_front(extra: &[String], ignored: &[String]) -> Option<Game> {
    game_at(unsafe { GetForegroundWindow() }, extra, ignored)
}

fn windows() -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(window).as_bool() {
                (*(list.0 as *mut Vec<HWND>)).push(window);
            }
        }
        true.into()
    }
    let mut out: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&mut out as *mut _ as isize)) };
    out
}

/// Any open game, in front or not.
pub fn any_open(extra: &[String], ignored: &[String]) -> Option<Game> {
    windows().into_iter().find_map(|w| game_at(w, extra, ignored))
}

/// The paths of all programs that have a window, for picking games by hand.
pub fn open_programs() -> Vec<String> {
    let mut out: Vec<String> = windows().into_iter().filter_map(|w| path_of(owner(w))).filter(|p| !p.to_lowercase().starts_with(r"c:\windows\")).collect();
    out.sort_by_key(|p| p.rsplit('\\').next().unwrap_or(p).to_lowercase());
    out.dedup();
    out
}
