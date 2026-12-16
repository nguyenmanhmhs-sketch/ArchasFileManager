//! QuickSwitch for Windows Common File Dialogs (`#32770` Open / Save dialogs).
//!
//! Detects when a standard Windows Open or Save dialog is the foreground window and navigates
//! it to a chosen folder or fills in a chosen file path without injecting DLLs or hijacking COM.

use std::path::Path;

use arke_core::wide;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, FindWindowExW, GetClassNameW, GetDlgItem, GetForegroundWindow, GetWindowTextLengthW,
    GetWindowTextW, IDOK, SendMessageW, SetForegroundWindow, WM_SETTEXT,
};
use windows::core::PCWSTR;

use crate::types::WindowRef;

/// A detected Windows Common File Dialog (`#32770`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommonDialog {
    pub hwnd: WindowRef,
    pub is_save: bool,
    pub title: String,
}

fn hwnd_of(r: WindowRef) -> HWND {
    HWND(r.raw() as *mut std::ffi::c_void)
}

fn ref_of(hwnd: HWND) -> WindowRef {
    WindowRef::from_raw(hwnd.0 as isize)
}

fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: `hwnd` is a window handle and `buf` is a valid mutable UTF-16 buffer.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn window_text(hwnd: HWND) -> String {
    // SAFETY: `hwnd` is a window handle.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: `buf` has capacity `len + 1`.
    let read = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if read <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..read as usize])
}

fn find_child(parent: HWND, class_name: &str) -> Option<HWND> {
    let cls = wide(std::ffi::OsStr::new(class_name));
    // SAFETY: `parent` is a window handle and `cls` is NUL-terminated.
    let child = unsafe { FindWindowExW(Some(parent), None, PCWSTR(cls.as_ptr()), PCWSTR::null()) };
    child.ok().filter(|h| !h.0.is_null())
}

/// Locates the File name `Edit` control inside a Windows `#32770` Open/Save dialog.
fn find_filename_edit(dialog: HWND) -> Option<HWND> {
    // Modern Vista+ IFileDialog hosts a `ComboBoxEx32` -> `ComboBox` -> `Edit` (or `Edit` id 1148).
    if let Some(combo_ex) = find_child(dialog, "ComboBoxEx32") {
        if let Some(combo) = find_child(combo_ex, "ComboBox")
            && let Some(edit) = find_child(combo, "Edit")
        {
            return Some(edit);
        }
        if let Some(edit) = find_child(combo_ex, "Edit") {
            return Some(edit);
        }
    }
    // Classic GetOpenFileName / GetSaveFileName uses control ID 1148 (`edt1` / `cmb13`).
    // SAFETY: `dialog` is a valid dialog handle.
    let dlg_item = unsafe { GetDlgItem(Some(dialog), 1148) };
    dlg_item.ok().filter(|h| !h.0.is_null())
}

/// Returns the foreground `#32770` Common File Dialog if one is active.
pub fn active_common_dialog() -> Option<CommonDialog> {
    // SAFETY: `GetForegroundWindow` takes no arguments and returns a handle or null.
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() || window_class(hwnd) != "#32770" {
        return None;
    }
    // Must look like a file dialog (has a File name edit control and an OK/Save/Open button).
    let _edit = find_filename_edit(hwnd)?;
    // SAFETY: `hwnd` is a valid dialog handle.
    let ok_btn = unsafe { GetDlgItem(Some(hwnd), IDOK.0) };
    let ok_btn = ok_btn.ok().filter(|h| !h.0.is_null())?;
    let ok_text = window_text(ok_btn).to_lowercase();
    let title = window_text(hwnd);
    let is_save = ok_text.contains("save")
        || ok_text.contains("lưu")
        || title.to_lowercase().contains("save");
    Some(CommonDialog {
        hwnd: ref_of(hwnd),
        is_save,
        title,
    })
}

/// Navigates `dialog_hwnd` to `target_path` (if it's a folder, restores any typed filename after
/// navigating; if it's a file, fills the path and confirms the dialog).
pub fn jump_dialog_to(dialog_hwnd: WindowRef, target_path: &Path) -> bool {
    let dialog = hwnd_of(dialog_hwnd);
    if dialog.0.is_null() || window_class(dialog) != "#32770" {
        return false;
    }
    let Some(edit) = find_filename_edit(dialog) else {
        return false;
    };
    // SAFETY: `dialog` is a valid dialog handle.
    let Ok(ok_btn) = (unsafe { GetDlgItem(Some(dialog), IDOK.0) }) else {
        return false;
    };
    if ok_btn.0.is_null() {
        return false;
    }

    let is_dir = target_path.is_dir();
    let previous_name = is_dir.then(|| window_text(edit));

    // SAFETY: brings the target dialog back to the foreground before updating its text.
    let _ = unsafe { SetForegroundWindow(dialog) };
    let wide_target = wide(target_path.as_os_str());
    // SAFETY: `wide_target` is NUL-terminated and valid for the duration of `SendMessageW`.
    unsafe {
        SendMessageW(
            edit,
            WM_SETTEXT,
            Some(WPARAM(0)),
            Some(LPARAM(wide_target.as_ptr() as isize)),
        );
    }
    // SAFETY: clicks the dialog's primary Open/Save button to navigate or accept.
    unsafe {
        SendMessageW(ok_btn, BM_CLICK, Some(WPARAM(0)), Some(LPARAM(0)));
    }

    // When jumping to a folder, give the dialog a moment to navigate and restore the file name.
    if let Some(prev) = previous_name
        && !prev.trim().is_empty()
    {
        std::thread::sleep(std::time::Duration::from_millis(80));
        let wide_prev = wide(std::ffi::OsStr::new(&prev));
        // SAFETY: `wide_prev` is NUL-terminated.
        unsafe {
            SendMessageW(
                edit,
                WM_SETTEXT,
                Some(WPARAM(0)),
                Some(LPARAM(wide_prev.as_ptr() as isize)),
            );
        }
    }
    true
}
