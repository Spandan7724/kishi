//! The clipboard and simulated keys: putting the replacement on the clipboard and pasting
//! it, and the copy fallback for reading a selection (which puts the clipboard back).

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL,
};

/// Clipboard formats that hold a GDI handle instead of memory. Windows makes them from the
/// memory formats saved alongside (a bitmap from its DIB), so they're skipped.
const GDI_FORMATS: [u32; 5] =
    [2 /* BITMAP */, 3 /* METAFILEPICT */, 9 /* PALETTE */, 14 /* ENHMETAFILE */, 0x82 /* DSPBITMAP */];

/// Open the clipboard, retrying briefly: another app may hold it for a moment.
fn open() -> Result<()> {
    let start = Instant::now();
    // SAFETY: no owner window; closed by the caller.
    while unsafe { OpenClipboard(std::ptr::null_mut()) } == 0 {
        if start.elapsed() > Duration::from_millis(200) {
            bail!("the clipboard is busy");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Copy bytes into a new movable global block (what `SetClipboardData` takes).
fn global_from(bytes: &[u8]) -> Option<HGLOBAL> {
    // SAFETY: the block is at least `bytes.len()` long and unlocked before it's returned.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if mem.is_null() {
            return None;
        }
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            GlobalFree(mem);
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        GlobalUnlock(mem);
        Some(mem)
    }
}

/// The bytes of a global block.
///
/// # Safety
/// `h` must be a valid global memory handle (the clipboard must be open if it's the
/// clipboard's).
unsafe fn bytes_of(h: HANDLE) -> Option<Vec<u8>> {
    unsafe {
        let size = GlobalSize(h);
        let p = GlobalLock(h) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, size).to_vec();
        GlobalUnlock(h);
        Some(v)
    }
}

/// Replace the clipboard with `text`. It stays there, so a manual paste still works.
pub fn set_text(text: &str) -> Result<()> {
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let bytes: Vec<u8> = utf16.iter().flat_map(|c| c.to_le_bytes()).collect();
    open()?;
    // SAFETY: the clipboard is open; on success it owns the block, otherwise it's freed.
    let ok = unsafe {
        EmptyClipboard();
        match global_from(&bytes) {
            Some(mem) => {
                let ok = !SetClipboardData(CF_UNICODETEXT as u32, mem).is_null();
                if !ok {
                    GlobalFree(mem);
                }
                ok
            }
            None => false,
        }
    };
    // SAFETY: opened above.
    unsafe { CloseClipboard() };
    if !ok {
        bail!("couldn't put the text on the clipboard");
    }
    Ok(())
}

/// The clipboard's text, if it has any.
fn text() -> Option<String> {
    open().ok()?;
    // SAFETY: the clipboard is open while the handle is read.
    let text = unsafe {
        let h = GetClipboardData(CF_UNICODETEXT as u32);
        if h.is_null() { None } else { bytes_of(h) }
    };
    // SAFETY: opened above.
    unsafe { CloseClipboard() };
    let bytes = text?;
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).take_while(|&u| u != 0).collect();
    Some(String::from_utf16_lossy(&units))
}

/// Everything on the clipboard, to put back after borrowing it.
pub struct Saved(Vec<(u32, Vec<u8>)>);

/// Save the clipboard. `None` when it holds something that can't be put back exactly
/// (a format that isn't plain memory and that Windows doesn't make from another one).
pub fn save() -> Option<Saved> {
    open().ok()?;
    let mut formats = Vec::new();
    let mut complete = true;
    // SAFETY: the clipboard is open for the whole walk.
    unsafe {
        let mut f = EnumClipboardFormats(0);
        while f != 0 {
            if !GDI_FORMATS.contains(&f) {
                let h = GetClipboardData(f);
                match if h.is_null() { None } else { bytes_of(h) } {
                    Some(bytes) => formats.push((f, bytes)),
                    None => complete = false,
                }
            }
            f = EnumClipboardFormats(f);
        }
        if CountClipboardFormats() > 0 && formats.is_empty() {
            complete = false;
        }
        CloseClipboard();
    }
    complete.then_some(Saved(formats))
}

/// Put a saved clipboard back.
pub fn restore(saved: Saved) {
    if open().is_err() {
        return;
    }
    // SAFETY: the clipboard is open; each block is owned by it once set, freed otherwise.
    unsafe {
        EmptyClipboard();
        for (f, bytes) in &saved.0 {
            if let Some(mem) = global_from(bytes)
                && SetClipboardData(*f, mem).is_null()
            {
                GlobalFree(mem);
            }
        }
        CloseClipboard();
    }
}

fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } },
    }
}

/// Press Ctrl+`letter` in the focused window.
pub fn send_ctrl(letter: u8) {
    let vk = letter.to_ascii_uppercase() as VIRTUAL_KEY;
    let keys = [key(VK_CONTROL, false), key(vk, false), key(vk, true), key(VK_CONTROL, true)];
    // SAFETY: well-formed input records.
    unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Copy the focused window's selection with Ctrl+C and read it, then put the clipboard
/// back. `None` if nothing was copied in time (no selection, or the app ignores Ctrl+C).
pub fn copy_selection() -> Option<String> {
    let saved = save()?;
    // SAFETY: a plain query.
    let before = unsafe { GetClipboardSequenceNumber() };
    send_ctrl(b'c');
    let start = Instant::now();
    let mut copied = None;
    while start.elapsed() < Duration::from_millis(250) {
        // SAFETY: a plain query.
        if unsafe { GetClipboardSequenceNumber() } != before {
            // Let the app finish writing all its formats.
            std::thread::sleep(Duration::from_millis(15));
            copied = text();
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if copied.is_some() {
        restore(saved);
    }
    copied.filter(|t| !t.trim().is_empty())
}
