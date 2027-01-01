//! Finding the graphics cards and choosing the one that does the work.

use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1};

use crate::{Context, Result};

#[derive(Clone, Debug)]
pub struct Gpu {
    pub name: String,
    /// Position in Windows' list, which DirectML and others also use.
    pub index: u32,
    /// In bytes, without what it can borrow from main memory.
    pub memory: u64,
    pub has_monitor: bool,
    pub adapter: IDXGIAdapter1,
}

pub fn list() -> Result<Vec<Gpu>> {
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.context("listing the graphics cards")?;
    let mut out: Vec<Gpu> = Vec::new();
    for index in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else { break };
        let Ok(about) = (unsafe { adapter.GetDesc1() }) else { continue };
        // Microsoft's software renderer.
        if about.VendorId == 0x1414 {
            continue;
        }
        let end = about.Description.iter().position(|c| *c == 0).unwrap_or(about.Description.len());
        let mut name = String::from_utf16_lossy(&about.Description[..end]).trim().to_string();
        // Two of the same card need different names.
        let same = out.iter().filter(|g| g.name == name || g.name.starts_with(&format!("{name} #"))).count();
        if same > 0 {
            name = format!("{name} #{}", same + 1);
        }
        out.push(Gpu {
            name,
            index,
            memory: about.DedicatedVideoMemory as u64,
            has_monitor: unsafe { adapter.EnumOutputs(0) }.is_ok(),
            adapter,
        });
    }
    Ok(out)
}

/// The card with this name. Otherwise a real card that no monitor uses, so that it doesn't slow down what is on screen,
/// and then the one with the most memory.
pub fn choose(cards: Vec<Gpu>, name: &str) -> Option<Gpu> {
    let named = cards.iter().position(|g| g.name == name);
    let automatic = || (0..cards.len()).max_by_key(|i| (!cards[*i].has_monitor && cards[*i].memory > 1 << 30, cards[*i].memory));
    let chosen = named.or_else(automatic)?;
    cards.into_iter().nth(chosen)
}
