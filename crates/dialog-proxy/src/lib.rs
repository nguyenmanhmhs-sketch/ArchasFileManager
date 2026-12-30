//! In-Process COM proxy DLL (`arke-dialog-proxy.dll`) for Windows `IFileOpenDialog` and
//! `IFileSaveDialog`. When registered under `HKCU\Software\Classes\CLSID\...`, forwards common
//! file dialog requests to `arke.exe --browse-dialog` and safely falls back to `System32\comdlg32.dll`
//! if spawning fails or inside `arke.exe` itself.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BrowseMode {
    #[default]
    Open,
    OpenMulti,
    Save,
    PickFolder,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileFilter {
    name: String,
    extensions: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct BrowseDialogRequest {
    mode: BrowseMode,
    title: Option<String>,
    initial_dir: Option<PathBuf>,
    default_name: Option<String>,
    #[serde(default)]
    default_extension: Option<String>,
    filters: Vec<FileFilter>,
    #[serde(default)]
    filter_index: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BrowseDialogReply {
    paths: Option<Vec<PathBuf>>,
    filter_index: usize,
}

fn clean_input_str(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].trim()
    } else {
        trimmed
    }
}

/// Splits a host-supplied `SetFileName` value into `(optional parent dir, optional bare filename)`
/// so apps passing a full path (e.g. IDM, Win32/MFC/Delphi) do not lock the Save target to the old
/// folder when the user navigates elsewhere.
fn split_initial_file_name(raw: Option<&str>) -> (Option<PathBuf>, Option<String>) {
    let Some(cleaned) = raw.map(clean_input_str).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let Some(sep) = cleaned.rfind(['\\', '/']) else {
        return (None, Some(cleaned.to_owned()));
    };
    let head = &cleaned[..sep];
    let tail = cleaned[sep + 1..].trim();
    let dir = if head.is_empty() || head.ends_with(':') {
        format!("{head}{}", &cleaned[sep..=sep])
    } else {
        head.to_owned()
    };
    let name = (!tail.is_empty()).then(|| tail.to_owned());
    (Some(PathBuf::from(dir)), name)
}

/// Normalizes a Windows path string: converts `/` to `\`, strips `\\?\UNC\` / `\\?\` verbatim
/// prefixes when the resulting path fits below `MAX_PATH` (248 UTF-16 units), and trims trailing
/// spaces/dots from the final segment (unless it is a drive root or `.`/`..`).
fn normalize_win_path_str(raw: &str) -> String {
    let mut s = raw.replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        let candidate = format!(r"\\{rest}");
        if candidate.encode_utf16().count() < 248 {
            s = candidate;
        }
    } else if let Some(rest) = s.strip_prefix(r"\\?\")
        && rest.encode_utf16().count() < 248
    {
        s = rest.to_owned();
    }
    if let Some(sep) = s.rfind('\\') {
        let tail = &s[sep + 1..];
        if !tail.is_empty() && tail != "." && tail != ".." {
            let trimmed = tail.trim_end_matches([' ', '.']);
            if !trimmed.is_empty() && trimmed.len() != tail.len() {
                s.truncate(sep + 1 + trimmed.len());
            }
        }
    }
    s
}

/// Treats a trailing segment as a real file extension only when it is 1..=10 ASCII alphanumeric
/// characters containing at least one ASCII letter (so dotted names like `Bao_cao_28.12` or
/// `..._23.12.2026_-_final-signed` still receive the default Save extension).
fn has_real_extension(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    !ext.is_empty()
        && ext.len() <= 10
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        && ext.bytes().any(|b| b.is_ascii_alphabetic())
}

fn append_save_extension(target: &mut PathBuf, ext: &str) {
    let ext = ext.trim().trim_start_matches('.');
    if ext.is_empty() || ext == "*" || has_real_extension(target) {
        return;
    }
    target.as_mut_os_string().push(".");
    target.as_mut_os_string().push(ext);
}

/// Microsoft's `IFileDialogEvents::OnFileOk` contract:
/// - `S_OK` (`0x00000000`): file accepted.
/// - `S_FALSE` (`0x00000001`): genuine veto.
/// - `E_NOTIMPL` (`0x80004001`): handler does not implement validation (Brave/Chromium/Edge);
///   must be treated as accepted, never as a veto.
fn is_on_file_ok_veto(hr_code: i32) -> bool {
    const HR_S_FALSE: i32 = 0x0000_0001;
    hr_code == HR_S_FALSE
}

/// Parses `arke.exe --browse-dialog`'s stdout JSON before checking its exit code so a teardown
/// crash (e.g. `0xc0000409`) after writing a valid reply never discards the user's pick.
fn resolve_child_reply(
    line: &str,
    status_ok: bool,
    status_desc: &str,
) -> Result<(BrowseDialogReply, Option<String>), String> {
    match serde_json::from_str::<BrowseDialogReply>(line.trim()) {
        Ok(reply) => {
            let warn = (!status_ok)
                .then(|| format!("status={status_desc} has_paths={}", reply.paths.is_some()));
            Ok((reply, warn))
        }
        Err(e) => {
            if status_ok {
                Err(format!("bad_json({e})"))
            } else {
                Err(format!("exit_status({status_desc})"))
            }
        }
    }
}

/// Returns `true` when the user selected a different `Save as type` / `Files of type` entry than
/// the dialog opened with, so hosts like Microsoft Word receive `IFileDialogEvents::OnTypeChange`.
fn should_notify_type_change(initial_filter_index: usize, selected_filter_index: usize) -> bool {
    initial_filter_index != selected_filter_index
}

fn filter_index_to_1based(idx: usize) -> u32 {
    u32::try_from(idx.saturating_add(1)).unwrap_or(u32::MAX)
}

fn parse_filter_extensions(spec: &str) -> Vec<String> {
    spec.split(';')
        .filter_map(|part| {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                return None;
            }
            if trimmed == "*.*" || trimmed == "*" {
                return Some("*".to_owned());
            }
            let ext = trimmed.trim_start_matches('*').trim_start_matches('.');
            if ext.is_empty() {
                Some("*".to_owned())
            } else {
                Some(ext.to_owned())
            }
        })
        .collect()
}

#[cfg(windows)]
mod win {
    use core::ffi::c_void;
    use std::collections::HashMap;
    use std::fs::OpenOptions;
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{
        CLASS_E_CLASSNOTAVAILABLE, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, ERROR_CANCELLED,
        HWND, MAX_PATH, S_FALSE, S_OK,
    };
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, WIN32_FIND_DATAW};
    use windows::Win32::System::Com::{
        CoTaskMemAlloc, CoTaskMemFree, CreateBindCtx, IBindCtx, IClassFactory, IClassFactory_Impl,
    };
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleFileNameW, GetModuleHandleExW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
    use windows::Win32::UI::Shell::{
        CDCONTROLSTATEF, CDCS_ENABLEDVISIBLE, FDAP, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT,
        FOS_FILEMUSTEXIST, FOS_NOREADONLYRETURN, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
        FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog, IFileDialog_Impl,
        IFileDialog2, IFileDialog2_Impl, IFileDialogCustomize, IFileDialogCustomize_Impl,
        IFileDialogEvents, IFileOpenDialog, IFileOpenDialog_Impl, IFileSaveDialog,
        IFileSaveDialog_Impl, IFileSystemBindData, IFileSystemBindData_Impl, IModalWindow,
        IModalWindow_Impl, IShellItem, IShellItemArray, IShellItemFilter,
        PropertiesSystem::IPropertyStore, SHCreateItemFromParsingName,
        SHCreateItemFromRelativeName, SHCreateShellItemArrayFromIDLists, SHGetIDListFromObject,
        SIGDN_FILESYSPATH, STR_FILE_SYS_BIND_DATA,
    };
    use windows::core::{
        BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknownImpl as _, Interface as _, PCWSTR, PWSTR,
        Ref, implement,
    };

    use super::{
        BrowseDialogReply, BrowseDialogRequest, BrowseMode, FileFilter, append_save_extension,
        filter_index_to_1based, is_on_file_ok_veto, normalize_win_path_str,
        parse_filter_extensions, resolve_child_reply, should_notify_type_change,
        split_initial_file_name,
    };

    static DLL_REF_COUNT: AtomicUsize = AtomicUsize::new(0);

    type DllGetClassObjectFn = unsafe extern "system" fn(
        rclsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT;

    fn ptr_to_string(p: PCWSTR) -> Option<String> {
        if p.is_null() {
            return None;
        }
        // SAFETY: caller/COM guarantees p is a NUL-terminated UTF-16 string.
        unsafe { p.to_string().ok() }
    }

    fn alloc_pwstr(s: &str) -> windows::core::Result<PWSTR> {
        let wide = arke_core::wide(s);
        let bytes = wide.len() * std::mem::size_of::<u16>();
        // SAFETY: CoTaskMemAlloc allocates `bytes` bytes for COM caller ownership.
        let mem = unsafe { CoTaskMemAlloc(bytes) } as *mut u16;
        if mem.is_null() {
            return Err(E_FAIL.into());
        }
        // SAFETY: mem has space for `wide.len()` u16 elements and does not overlap `wide`.
        unsafe {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), mem, wide.len());
        }
        Ok(PWSTR(mem))
    }

    fn shell_item_path(item: &IShellItem) -> Option<PathBuf> {
        // SAFETY: item is a valid IShellItem; CoTaskMemFree frees the returned PWSTR.
        unsafe {
            let pw = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let s = pw.to_string().ok();
            CoTaskMemFree(Some(pw.0 as *const c_void));
            s.map(PathBuf::from)
        }
    }

    #[implement(IFileSystemBindData)]
    struct FileSystemBindData(Mutex<WIN32_FIND_DATAW>);

    impl IFileSystemBindData_Impl for FileSystemBindData_Impl {
        fn SetFindData(&self, pfd: *const WIN32_FIND_DATAW) -> windows::core::Result<()> {
            if pfd.is_null() {
                return Err(E_INVALIDARG.into());
            }
            // SAFETY: pfd is non-null per COM contract and check above.
            *self.0.lock() = unsafe { *pfd };
            Ok(())
        }

        fn GetFindData(&self, pfd: *mut WIN32_FIND_DATAW) -> windows::core::Result<()> {
            if pfd.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: pfd is non-null per COM contract and check above.
            unsafe {
                *pfd = *self.0.lock();
            }
            Ok(())
        }
    }

    fn normalize_win_path(path: &Path) -> PathBuf {
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        PathBuf::from(normalize_win_path_str(&abs.to_string_lossy()))
    }

    fn path_to_shell_item(path: &Path) -> windows::core::Result<IShellItem> {
        let path = normalize_win_path(path);
        let wide = HSTRING::from(path.as_os_str());
        // SAFETY: SHCreateItemFromParsingName succeeds for existing paths.
        if let Ok(item) = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&wide, None) } {
            return Ok(item);
        }
        // For non-existent Save As paths, pass a bind context with FILE_ATTRIBUTE_NORMAL.
        let mut fd = WIN32_FIND_DATAW::default();
        fd.dwFileAttributes = FILE_ATTRIBUTE_NORMAL.0;
        if let Some(name) = path.file_name() {
            let name_wide: Vec<u16> = name.to_string_lossy().encode_utf16().collect();
            let max_len = fd.cFileName.len().saturating_sub(1);
            let copy_len = name_wide.len().min(max_len);
            fd.cFileName[..copy_len].copy_from_slice(&name_wide[..copy_len]);
        }
        let bind_data: IFileSystemBindData = FileSystemBindData(Mutex::new(fd)).into();
        // SAFETY: CreateBindCtx and RegisterObjectParam create a standard Win32 bind context.
        let ctx: IBindCtx = unsafe { CreateBindCtx(0)? };
        // SAFETY: registering IFileSystemBindData on the newly created bind context.
        unsafe { ctx.RegisterObjectParam(STR_FILE_SYS_BIND_DATA, &bind_data)? };
        // SAFETY: SHCreateItemFromParsingName with bind context supports non-existent NTFS paths.
        if let Ok(item) = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&wide, &ctx) } {
            return Ok(item);
        }
        // Fallback for virtual/cloud drives (DriveFS/WinFsp) where parsing a missing child fails.
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            let parent_wide = HSTRING::from(parent.as_os_str());
            let name_wide = HSTRING::from(name);
            // SAFETY: resolving existing parent IShellItem then creating relative child item.
            if let Ok(parent_item) =
                unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&parent_wide, None) }
            {
                return unsafe { SHCreateItemFromRelativeName(&parent_item, &name_wide, &ctx) };
            }
        }
        // SAFETY: return original parsing error for diagnostics.
        unsafe { SHCreateItemFromParsingName(&wide, &ctx) }
    }

    fn current_dll_dir() -> Option<PathBuf> {
        let mut hmod = windows::Win32::Foundation::HMODULE::default();
        // SAFETY: passing the address of this function with UNCHANGED_REFCOUNT resolves our DLL HMODULE.
        let ok = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                PCWSTR(current_dll_dir as *const u16),
                &raw mut hmod,
            )
        };
        if ok.is_err() {
            return None;
        }
        let mut buf = vec![0u16; MAX_PATH as usize];
        // SAFETY: buf is a valid mutable UTF-16 buffer.
        let len = unsafe { GetModuleFileNameW(Some(hmod), &mut buf) } as usize;
        if len == 0 {
            return None;
        }
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        path.parent().map(Path::to_path_buf)
    }

    const DIAG_LOG_MAX_BYTES: u64 = 256 * 1024;

    #[cfg(target_arch = "x86")]
    const ARCH_LABEL: &str = "x86";
    #[cfg(target_arch = "x86_64")]
    const ARCH_LABEL: &str = "x64";
    #[cfg(target_arch = "aarch64")]
    const ARCH_LABEL: &str = "arm64";
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
    const ARCH_LABEL: &str = "other";

    fn host_exe_path() -> Option<PathBuf> {
        let mut buf = vec![0u16; MAX_PATH as usize];
        // SAFETY: None queries the current process executable path.
        let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
        if len == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    }

    fn host_is_arke_exe() -> bool {
        host_exe_path().is_some_and(|exe| {
            exe.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("arke.exe"))
        })
    }

    fn diag_log_candidates() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            paths.push(PathBuf::from(local).join("Arke").join("dialog-proxy.log"));
        }
        if let Some(temp) = std::env::var_os("TEMP") {
            paths.push(PathBuf::from(temp).join("arke-dialog-proxy.log"));
        }
        paths
    }

    fn diag_log(event: &str, detail: &str) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let pid = std::process::id();
        let host = host_exe_path().map_or_else(
            || "<unknown>".to_owned(),
            |p| p.to_string_lossy().into_owned(),
        );
        let line =
            format!("[{ts}] pid={pid} arch={ARCH_LABEL} host=\"{host}\" {event}: {detail}\n");
        for path in diag_log_candidates() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let truncate = std::fs::metadata(&path).is_ok_and(|m| m.len() >= DIAG_LOG_MAX_BYTES);
            let opened = OpenOptions::new()
                .create(true)
                .write(true)
                .append(!truncate)
                .truncate(truncate)
                .open(&path);
            if let Ok(mut file) = opened
                && file.write_all(line.as_bytes()).is_ok()
            {
                return;
            }
        }
    }

    fn system_comdlg_get_class_object(
        rclsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT {
        // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32 loads Microsoft's comdlg32.dll from System32.
        let Ok(hmod) = (unsafe {
            LoadLibraryExW(
                windows::core::w!("comdlg32.dll"),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }) else {
            return E_FAIL;
        };
        // SAFETY: "DllGetClassObject" is a standard exported COM entry point in comdlg32.dll.
        let Some(proc_addr) = (unsafe {
            windows::Win32::System::LibraryLoader::GetProcAddress(
                hmod,
                windows::core::s!("DllGetClassObject"),
            )
        }) else {
            return E_FAIL;
        };
        // SAFETY: DllGetClassObject has the standard COM factory export signature.
        let func: DllGetClassObjectFn = unsafe { std::mem::transmute(proc_addr) };
        // SAFETY: forwarding caller COM pointers directly to System32 comdlg32.dll.
        unsafe { func(rclsid, riid, ppv) }
    }

    fn create_system_dialog(is_save: bool) -> windows::core::Result<IFileDialog> {
        let clsid = if is_save {
            FileSaveDialog
        } else {
            FileOpenDialog
        };
        let mut factory_ptr: *mut c_void = std::ptr::null_mut();
        let hr = system_comdlg_get_class_object(
            &raw const clsid,
            &IClassFactory::IID,
            &raw mut factory_ptr,
        );
        hr.ok()?;
        // SAFETY: factory_ptr was created by comdlg32.dll's DllGetClassObject for IClassFactory.
        let factory: IClassFactory = unsafe { IClassFactory::from_raw(factory_ptr) };
        // SAFETY: CreateInstance creates the native Windows IFileDialog.
        unsafe { factory.CreateInstance(None) }
    }

    fn default_dialog_options(is_save: bool) -> FILEOPENDIALOGOPTIONS {
        if is_save {
            FOS_OVERWRITEPROMPT | FOS_NOREADONLYRETURN | FOS_PATHMUSTEXIST
        } else {
            FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST
        }
    }

    #[derive(Default)]
    struct DialogState {
        is_save: bool,
        title: Option<String>,
        file_name: Option<String>,
        default_extension: Option<String>,
        initial_folder: Option<PathBuf>,
        default_folder: Option<PathBuf>,
        options: FILEOPENDIALOGOPTIONS,
        filters: Vec<(String, String)>,
        file_type_index: u32,
        results: Vec<PathBuf>,
        selected_filter_index: usize,
        fallback_inner: Option<IFileDialog>,
        events: HashMap<u32, IFileDialogEvents>,
        next_cookie: u32,
        custom_checks: HashMap<u32, bool>,
        custom_edits: HashMap<u32, String>,
        custom_selected: HashMap<u32, u32>,
        custom_states: HashMap<u32, CDCONTROLSTATEF>,
        custom_item_states: HashMap<(u32, u32), CDCONTROLSTATEF>,
        custom_items: HashMap<u32, Vec<u32>>,
    }

    impl DialogState {
        fn mode(&self) -> BrowseMode {
            if self.is_save {
                BrowseMode::Save
            } else if (self.options & FOS_PICKFOLDERS) != FILEOPENDIALOGOPTIONS(0) {
                BrowseMode::PickFolder
            } else if (self.options & FOS_ALLOWMULTISELECT) != FILEOPENDIALOGOPTIONS(0) {
                BrowseMode::OpenMulti
            } else {
                BrowseMode::Open
            }
        }

        fn to_request(&self) -> BrowseDialogRequest {
            let filters = self
                .filters
                .iter()
                .map(|(name, spec)| FileFilter {
                    name: name.clone(),
                    extensions: parse_filter_extensions(spec),
                })
                .collect();
            let (name_dir, clean_name) = split_initial_file_name(self.file_name.as_deref());
            BrowseDialogRequest {
                mode: self.mode(),
                title: self.title.clone(),
                initial_dir: self
                    .initial_folder
                    .clone()
                    .or_else(|| self.default_folder.clone())
                    .or(name_dir),
                default_name: clean_name,
                default_extension: self.default_extension.clone(),
                filters,
                filter_index: self.file_type_index.saturating_sub(1) as usize,
            }
        }

        fn replay_onto(&self, inner: &IFileDialog) {
            // SAFETY: inner is a valid native IFileDialog created from comdlg32.dll.
            unsafe {
                let _ = inner.SetOptions(self.options);
                if let Some(title) = &self.title {
                    let _ = inner.SetTitle(&HSTRING::from(title.as_str()));
                }
                if let Some(name) = &self.file_name {
                    let _ = inner.SetFileName(&HSTRING::from(name.as_str()));
                }
                if let Some(ext) = &self.default_extension {
                    let _ = inner.SetDefaultExtension(&HSTRING::from(ext.as_str()));
                }
                if let Some(folder) = &self.default_folder
                    && let Ok(item) = path_to_shell_item(folder)
                {
                    let _ = inner.SetDefaultFolder(&item);
                }
                if let Some(folder) = &self.initial_folder
                    && let Ok(item) = path_to_shell_item(folder)
                {
                    let _ = inner.SetFolder(&item);
                }
                if !self.filters.is_empty() {
                    let wide_pairs: Vec<(Vec<u16>, Vec<u16>)> = self
                        .filters
                        .iter()
                        .map(|(n, s)| (arke_core::wide(n), arke_core::wide(s)))
                        .collect();
                    let specs: Vec<COMDLG_FILTERSPEC> = wide_pairs
                        .iter()
                        .map(|(n, s)| COMDLG_FILTERSPEC {
                            pszName: PCWSTR(n.as_ptr()),
                            pszSpec: PCWSTR(s.as_ptr()),
                        })
                        .collect();
                    let _ = inner.SetFileTypes(&specs);
                    if self.file_type_index > 0 {
                        let _ = inner.SetFileTypeIndex(self.file_type_index);
                    }
                }
            }
        }
    }

    fn run_arke_browse_dialog(req: &BrowseDialogRequest) -> Result<BrowseDialogReply, String> {
        let dir = current_dll_dir().ok_or_else(|| "cannot_resolve_dll_dir".to_owned())?;
        let exe = dir.join("arke.exe");
        if !exe.is_file() {
            return Err(format!("missing_exe({})", exe.display()));
        }
        let json = serde_json::to_string(req).map_err(|e| format!("serialize_err({e})"))?;
        let mut child = Command::new(&exe)
            .arg("--browse-dialog")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("spawn_err({e})"))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{json}");
        }
        let mut line = String::new();
        if let Some(stdout) = child.stdout.take() {
            let _ = BufReader::new(stdout).read_line(&mut line);
        }
        let status = child.wait().map_err(|e| format!("wait_err({e})"))?;
        let status_desc = status.to_string();
        let (reply, warn) = resolve_child_reply(&line, status.success(), &status_desc)?;
        if let Some(detail) = warn {
            diag_log("ChildExitAfterReply", &detail);
        }
        Ok(reply)
    }

    #[implement(
        IModalWindow,
        IFileDialog,
        IFileDialog2,
        IFileOpenDialog,
        IFileSaveDialog,
        IFileDialogCustomize
    )]
    struct ProxyFileDialog {
        state: Mutex<DialogState>,
    }

    impl ProxyFileDialog {
        fn new(is_save: bool) -> Self {
            DLL_REF_COUNT.fetch_add(1, Ordering::Relaxed);
            Self {
                state: Mutex::new(DialogState {
                    is_save,
                    options: default_dialog_options(is_save),
                    file_type_index: 1,
                    ..Default::default()
                }),
            }
        }
    }

    impl Drop for ProxyFileDialog {
        fn drop(&mut self) {
            DLL_REF_COUNT.fetch_sub(1, Ordering::Relaxed);
        }
    }

    impl IModalWindow_Impl for ProxyFileDialog_Impl {
        fn Show(&self, hwndowner: HWND) -> windows::core::Result<()> {
            let req = {
                let mut st = self.state.lock();
                st.results.clear();
                st.fallback_inner = None;
                st.to_request()
            };
            let initial_filter_index = req.filter_index;
            diag_log(
                "Show",
                &format!(
                    "mode={:?} initial_dir={:?} default_name={:?} filters={} filter_index={}",
                    req.mode,
                    req.initial_dir,
                    req.default_name,
                    req.filters.len(),
                    req.filter_index
                ),
            );
            match run_arke_browse_dialog(&req) {
                Ok(reply) => {
                    return match reply.paths {
                        Some(mut paths) if !paths.is_empty() => {
                            for p in &mut paths {
                                *p = normalize_win_path(p);
                            }
                            let type_changed =
                                should_notify_type_change(initial_filter_index, reply.filter_index);
                            let sinks: Vec<IFileDialogEvents> = {
                                let mut st = self.state.lock();
                                st.selected_filter_index = reply.filter_index;
                                st.file_type_index = filter_index_to_1based(reply.filter_index);
                                if st.is_save
                                    && !type_changed
                                    && let Some(ext) = st.default_extension.as_deref()
                                {
                                    for p in &mut paths {
                                        append_save_extension(p, ext);
                                    }
                                }
                                st.results = paths.clone();
                                st.events.values().cloned().collect()
                            };
                            if !sinks.is_empty() {
                                let dlg: IFileDialog = self.to_interface();
                                for sink in &sinks {
                                    // SAFETY: sink is a valid caller-supplied IFileDialogEvents.
                                    let _ = unsafe { sink.OnFolderChange(&dlg) };
                                    if type_changed {
                                        // Notify hosts like Microsoft Word/Excel/PowerPoint when
                                        // the user changed "Save as type" (e.g. DOCX -> PDF);
                                        // without `OnTypeChange`, Office keeps its initial export
                                        // format and appends `.docx` onto `.pdf` filenames.
                                        // SAFETY: sink is a valid caller-supplied
                                        // IFileDialogEvents and dlg is a valid IFileDialog.
                                        let hr = unsafe {
                                            (windows::core::Interface::vtable(sink).OnTypeChange)(
                                                windows::core::Interface::as_raw(sink),
                                                windows::core::Interface::as_raw(&dlg),
                                            )
                                        };
                                        diag_log(
                                            "OnTypeChange",
                                            &format!(
                                                "old={initial_filter_index} new={} hr=0x{:08x}",
                                                reply.filter_index, hr.0
                                            ),
                                        );
                                    }
                                    // Call the raw vtable directly so we inspect the exact HRESULT:
                                    // `windows-rs` turns `E_NOTIMPL` (returned by Brave/Chromium)
                                    // into `Err` while treating `S_FALSE` (the real veto) as `Ok`.
                                    // SAFETY: sink is a valid caller-supplied IFileDialogEvents
                                    // and dlg is a valid IFileDialog.
                                    let hr = unsafe {
                                        (windows::core::Interface::vtable(sink).OnFileOk)(
                                            windows::core::Interface::as_raw(sink),
                                            windows::core::Interface::as_raw(&dlg),
                                        )
                                    };
                                    if is_on_file_ok_veto(hr.0) {
                                        diag_log("OnFileOkVeto", &format!("hr=0x{:08x}", hr.0));
                                        return Err(ERROR_CANCELLED.into());
                                    }
                                    if hr != S_OK && hr != E_NOTIMPL {
                                        diag_log("OnFileOkErr", &format!("hr=0x{:08x}", hr.0));
                                    }
                                }
                            }
                            diag_log(
                                "ShowResult",
                                &format!(
                                    "ok count={} filter_index={} first={:?}",
                                    paths.len(),
                                    reply.filter_index,
                                    paths.first()
                                ),
                            );
                            Ok(())
                        }
                        _ => {
                            let mut st = self.state.lock();
                            st.selected_filter_index = reply.filter_index;
                            st.file_type_index = filter_index_to_1based(reply.filter_index);
                            drop(st);
                            diag_log("ShowResult", "cancelled");
                            Err(ERROR_CANCELLED.into())
                        }
                    };
                }
                Err(reason) => {
                    diag_log("ShowFallback", &reason);
                }
            }
            // Fallback to native System32 comdlg32.dll if arke.exe cannot be spawned.
            let is_save = self.state.lock().is_save;
            let inner = create_system_dialog(is_save)?;
            self.state.lock().replay_onto(&inner);
            // SAFETY: inner is a valid native IFileDialog.
            let res = unsafe { inner.Show(Some(hwndowner)) };
            self.state.lock().fallback_inner = Some(inner);
            res
        }
    }

    impl IFileDialog_Impl for ProxyFileDialog_Impl {
        fn SetFileTypes(
            &self,
            cfiletypes: u32,
            rgfilterspec: *const COMDLG_FILTERSPEC,
        ) -> windows::core::Result<()> {
            if cfiletypes > 0 && rgfilterspec.is_null() {
                return Err(E_INVALIDARG.into());
            }
            // SAFETY: caller provides `cfiletypes` valid COMDLG_FILTERSPEC entries.
            let slice = unsafe { std::slice::from_raw_parts(rgfilterspec, cfiletypes as usize) };
            let filters = slice
                .iter()
                .map(|spec| {
                    (
                        ptr_to_string(spec.pszName).unwrap_or_default(),
                        ptr_to_string(spec.pszSpec).unwrap_or_else(|| "*.*".to_owned()),
                    )
                })
                .collect();
            self.state.lock().filters = filters;
            Ok(())
        }

        fn SetFileTypeIndex(&self, ifiletype: u32) -> windows::core::Result<()> {
            let mut st = self.state.lock();
            st.file_type_index = ifiletype;
            st.selected_filter_index = ifiletype.saturating_sub(1) as usize;
            Ok(())
        }

        fn GetFileTypeIndex(&self) -> windows::core::Result<u32> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner {
                // SAFETY: inner is a valid native IFileDialog.
                return unsafe { inner.GetFileTypeIndex() };
            }
            Ok(filter_index_to_1based(st.selected_filter_index))
        }

        fn Advise(&self, pfde: Ref<'_, IFileDialogEvents>) -> windows::core::Result<u32> {
            let sink = pfde.ok()?;
            let mut st = self.state.lock();
            st.next_cookie = st.next_cookie.wrapping_add(1).max(1);
            let cookie = st.next_cookie;
            st.events.insert(cookie, sink.clone());
            Ok(cookie)
        }

        fn Unadvise(&self, dwcookie: u32) -> windows::core::Result<()> {
            if self.state.lock().events.remove(&dwcookie).is_some() {
                Ok(())
            } else {
                Err(E_INVALIDARG.into())
            }
        }

        fn SetOptions(&self, fos: FILEOPENDIALOGOPTIONS) -> windows::core::Result<()> {
            self.state.lock().options = fos;
            Ok(())
        }

        fn GetOptions(&self) -> windows::core::Result<FILEOPENDIALOGOPTIONS> {
            Ok(self.state.lock().options)
        }

        fn SetDefaultFolder(&self, psi: Ref<'_, IShellItem>) -> windows::core::Result<()> {
            if let Some(item) = psi.as_ref() {
                self.state.lock().default_folder = shell_item_path(item);
            }
            Ok(())
        }

        fn SetFolder(&self, psi: Ref<'_, IShellItem>) -> windows::core::Result<()> {
            if let Some(item) = psi.as_ref() {
                self.state.lock().initial_folder = shell_item_path(item);
            }
            Ok(())
        }

        fn GetFolder(&self) -> windows::core::Result<IShellItem> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner {
                // SAFETY: inner is a valid native IFileDialog.
                return unsafe { inner.GetFolder() };
            }
            let folder = st
                .results
                .first()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .or_else(|| st.initial_folder.clone())
                .or_else(|| st.default_folder.clone())
                .ok_or(E_FAIL)?;
            path_to_shell_item(&folder)
        }

        fn GetCurrentSelection(&self) -> windows::core::Result<IShellItem> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner {
                // SAFETY: inner is a valid native IFileDialog.
                return unsafe { inner.GetCurrentSelection() };
            }
            drop(st);
            self.GetResult()
        }

        fn SetFileName(&self, pszname: &PCWSTR) -> windows::core::Result<()> {
            self.state.lock().file_name = ptr_to_string(*pszname);
            Ok(())
        }

        fn GetFileName(&self) -> windows::core::Result<PWSTR> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner {
                // SAFETY: inner is a valid native IFileDialog.
                return unsafe { inner.GetFileName() };
            }
            let name = st
                .results
                .first()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .or_else(|| st.file_name.clone())
                .ok_or(E_FAIL)?;
            alloc_pwstr(&name)
        }

        fn SetTitle(&self, psztitle: &PCWSTR) -> windows::core::Result<()> {
            self.state.lock().title = ptr_to_string(*psztitle);
            Ok(())
        }

        fn SetOkButtonLabel(&self, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetFileNameLabel(&self, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn GetResult(&self) -> windows::core::Result<IShellItem> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner {
                // SAFETY: inner is a valid native IFileDialog.
                return unsafe { inner.GetResult() };
            }
            let first = st.results.first().ok_or(E_FAIL)?;
            path_to_shell_item(first).inspect_err(|err| {
                diag_log("GetResultErr", &format!("path={first:?} err={err:?}"));
            })
        }

        fn AddPlace(&self, _: Ref<'_, IShellItem>, _: FDAP) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetDefaultExtension(&self, pszdefaultextension: &PCWSTR) -> windows::core::Result<()> {
            self.state.lock().default_extension = ptr_to_string(*pszdefaultextension);
            Ok(())
        }

        fn Close(&self, _: HRESULT) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetClientGuid(&self, _: *const GUID) -> windows::core::Result<()> {
            Ok(())
        }

        fn ClearClientData(&self) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetFilter(&self, _: Ref<'_, IShellItemFilter>) -> windows::core::Result<()> {
            Ok(())
        }
    }

    impl IFileDialog2_Impl for ProxyFileDialog_Impl {
        fn SetCancelButtonLabel(&self, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetNavigationRoot(&self, psi: Ref<'_, IShellItem>) -> windows::core::Result<()> {
            if let Some(item) = psi.as_ref()
                && let Some(path) = shell_item_path(item)
            {
                diag_log("SetNavigationRoot", &format!("{path:?}"));
                let mut st = self.state.lock();
                if st.default_folder.is_none() {
                    st.default_folder = Some(path);
                }
            }
            Ok(())
        }
    }

    impl IFileDialogCustomize_Impl for ProxyFileDialog_Impl {
        fn EnableOpenDropDown(&self, _: u32) -> windows::core::Result<()> {
            Ok(())
        }

        fn AddMenu(&self, dwidctl: u32, _: &PCWSTR) -> windows::core::Result<()> {
            self.state.lock().custom_items.entry(dwidctl).or_default();
            Ok(())
        }

        fn AddPushButton(&self, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn AddComboBox(&self, dwidctl: u32) -> windows::core::Result<()> {
            self.state.lock().custom_items.entry(dwidctl).or_default();
            Ok(())
        }

        fn AddRadioButtonList(&self, dwidctl: u32) -> windows::core::Result<()> {
            self.state.lock().custom_items.entry(dwidctl).or_default();
            Ok(())
        }

        fn AddCheckButton(
            &self,
            dwidctl: u32,
            _: &PCWSTR,
            bchecked: BOOL,
        ) -> windows::core::Result<()> {
            self.state
                .lock()
                .custom_checks
                .insert(dwidctl, bchecked.as_bool());
            Ok(())
        }

        fn AddEditBox(&self, dwidctl: u32, psztext: &PCWSTR) -> windows::core::Result<()> {
            self.state
                .lock()
                .custom_edits
                .insert(dwidctl, ptr_to_string(*psztext).unwrap_or_default());
            Ok(())
        }

        fn AddSeparator(&self, _: u32) -> windows::core::Result<()> {
            Ok(())
        }

        fn AddText(&self, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetControlLabel(&self, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn GetControlState(&self, dwidctl: u32) -> windows::core::Result<CDCONTROLSTATEF> {
            Ok(self
                .state
                .lock()
                .custom_states
                .get(&dwidctl)
                .copied()
                .unwrap_or(CDCS_ENABLEDVISIBLE))
        }

        fn SetControlState(
            &self,
            dwidctl: u32,
            dwstate: CDCONTROLSTATEF,
        ) -> windows::core::Result<()> {
            self.state.lock().custom_states.insert(dwidctl, dwstate);
            Ok(())
        }

        fn GetEditBoxText(&self, dwidctl: u32) -> windows::core::Result<*mut u16> {
            let text = self
                .state
                .lock()
                .custom_edits
                .get(&dwidctl)
                .cloned()
                .unwrap_or_default();
            alloc_pwstr(&text).map(|p| p.0)
        }

        fn SetEditBoxText(&self, dwidctl: u32, psztext: &PCWSTR) -> windows::core::Result<()> {
            self.state
                .lock()
                .custom_edits
                .insert(dwidctl, ptr_to_string(*psztext).unwrap_or_default());
            Ok(())
        }

        fn GetCheckButtonState(&self, dwidctl: u32) -> windows::core::Result<BOOL> {
            let checked = self
                .state
                .lock()
                .custom_checks
                .get(&dwidctl)
                .copied()
                .unwrap_or(false);
            Ok(BOOL::from(checked))
        }

        fn SetCheckButtonState(&self, dwidctl: u32, bchecked: BOOL) -> windows::core::Result<()> {
            self.state
                .lock()
                .custom_checks
                .insert(dwidctl, bchecked.as_bool());
            Ok(())
        }

        fn AddControlItem(
            &self,
            dwidctl: u32,
            dwiditem: u32,
            _: &PCWSTR,
        ) -> windows::core::Result<()> {
            let mut st = self.state.lock();
            st.custom_items.entry(dwidctl).or_default().push(dwiditem);
            st.custom_selected.entry(dwidctl).or_insert(dwiditem);
            Ok(())
        }

        fn RemoveControlItem(&self, dwidctl: u32, dwiditem: u32) -> windows::core::Result<()> {
            let mut st = self.state.lock();
            if let Some(items) = st.custom_items.get_mut(&dwidctl) {
                items.retain(|&id| id != dwiditem);
            }
            if st.custom_selected.get(&dwidctl) == Some(&dwiditem) {
                st.custom_selected.remove(&dwidctl);
            }
            st.custom_item_states.remove(&(dwidctl, dwiditem));
            Ok(())
        }

        fn RemoveAllControlItems(&self, dwidctl: u32) -> windows::core::Result<()> {
            let mut st = self.state.lock();
            if let Some(items) = st.custom_items.get_mut(&dwidctl) {
                items.clear();
            }
            st.custom_selected.remove(&dwidctl);
            st.custom_item_states.retain(|&(c, _), _| c != dwidctl);
            Ok(())
        }

        fn GetControlItemState(
            &self,
            dwidctl: u32,
            dwiditem: u32,
        ) -> windows::core::Result<CDCONTROLSTATEF> {
            Ok(self
                .state
                .lock()
                .custom_item_states
                .get(&(dwidctl, dwiditem))
                .copied()
                .unwrap_or(CDCS_ENABLEDVISIBLE))
        }

        fn SetControlItemState(
            &self,
            dwidctl: u32,
            dwiditem: u32,
            dwstate: CDCONTROLSTATEF,
        ) -> windows::core::Result<()> {
            self.state
                .lock()
                .custom_item_states
                .insert((dwidctl, dwiditem), dwstate);
            Ok(())
        }

        fn GetSelectedControlItem(&self, dwidctl: u32) -> windows::core::Result<u32> {
            self.state
                .lock()
                .custom_selected
                .get(&dwidctl)
                .copied()
                .ok_or_else(|| E_FAIL.into())
        }

        fn SetSelectedControlItem(&self, dwidctl: u32, dwiditem: u32) -> windows::core::Result<()> {
            self.state.lock().custom_selected.insert(dwidctl, dwiditem);
            Ok(())
        }

        fn StartVisualGroup(&self, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }

        fn EndVisualGroup(&self) -> windows::core::Result<()> {
            Ok(())
        }

        fn MakeProminent(&self, _: u32) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetControlItemText(&self, _: u32, _: u32, _: &PCWSTR) -> windows::core::Result<()> {
            Ok(())
        }
    }

    impl IFileOpenDialog_Impl for ProxyFileDialog_Impl {
        fn GetResults(&self) -> windows::core::Result<IShellItemArray> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner
                && let Ok(open) = inner.cast::<IFileOpenDialog>()
            {
                // SAFETY: open is a valid native IFileOpenDialog.
                return unsafe { open.GetResults() };
            }
            if st.results.is_empty() {
                return Err(E_FAIL.into());
            }
            let mut pidls: Vec<*const ITEMIDLIST> = Vec::with_capacity(st.results.len());
            for path in &st.results {
                match path_to_shell_item(path) {
                    Ok(item) => {
                        // SAFETY: SHGetIDListFromObject allocates a PIDL freed with CoTaskMemFree below.
                        if let Ok(pidl) = unsafe { SHGetIDListFromObject(&item) } {
                            pidls.push(pidl as *const ITEMIDLIST);
                        }
                    }
                    Err(err) => {
                        diag_log("GetResultsErr", &format!("path={path:?} err={err:?}"));
                    }
                }
            }
            if pidls.is_empty() {
                return Err(E_FAIL.into());
            }
            // SAFETY: pidls contains valid ITEMIDLIST pointers for the duration of the call.
            let arr = unsafe { SHCreateShellItemArrayFromIDLists(&pidls) };
            for pidl in pidls {
                // SAFETY: each pidl was allocated by SHGetIDListFromObject.
                unsafe { CoTaskMemFree(Some(pidl as *const c_void)) };
            }
            arr
        }

        fn GetSelectedItems(&self) -> windows::core::Result<IShellItemArray> {
            self.GetResults()
        }
    }

    impl IFileSaveDialog_Impl for ProxyFileDialog_Impl {
        fn SetSaveAsItem(&self, psi: Ref<'_, IShellItem>) -> windows::core::Result<()> {
            if let Some(item) = psi.as_ref()
                && let Some(path) = shell_item_path(item)
            {
                let mut st = self.state.lock();
                st.initial_folder = path.parent().map(Path::to_path_buf);
                st.file_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            }
            Ok(())
        }

        fn SetProperties(&self, _: Ref<'_, IPropertyStore>) -> windows::core::Result<()> {
            Ok(())
        }

        fn SetCollectedProperties(
            &self,
            _: Ref<'_, windows::Win32::UI::Shell::PropertiesSystem::IPropertyDescriptionList>,
            _: BOOL,
        ) -> windows::core::Result<()> {
            Ok(())
        }

        fn GetProperties(&self) -> windows::core::Result<IPropertyStore> {
            Err(E_NOTIMPL.into())
        }

        fn ApplyProperties(
            &self,
            _: Ref<'_, IShellItem>,
            _: Ref<'_, IPropertyStore>,
            _: HWND,
            _: Ref<'_, IFileOperationProgressSink>,
        ) -> windows::core::Result<()> {
            Ok(())
        }
    }

    use windows::Win32::UI::Shell::IFileOperationProgressSink;

    #[implement(IClassFactory)]
    struct DialogFactory {
        is_save: bool,
    }

    impl IClassFactory_Impl for DialogFactory_Impl {
        fn CreateInstance(
            &self,
            punkouter: Ref<'_, IUnknown>,
            riid: *const GUID,
            ppvobject: *mut *mut c_void,
        ) -> windows::core::Result<()> {
            if !punkouter.is_null() {
                return Err(windows::Win32::Foundation::CLASS_E_NOAGGREGATION.into());
            }
            let obj: IUnknown = ProxyFileDialog::new(self.is_save).into();
            // SAFETY: COM guarantees riid and ppvobject are valid out pointers.
            let hr = unsafe { obj.query(riid, ppvobject) };
            // SAFETY: COM guarantees riid is non-null when querying.
            let riid_dbg = if riid.is_null() {
                "<null>".to_owned()
            } else {
                format!("{:?}", unsafe { *riid })
            };
            diag_log(
                "CreateInstance",
                &format!("is_save={} riid={riid_dbg} hr=0x{:08x}", self.is_save, hr.0),
            );
            hr.ok()
        }

        fn LockServer(&self, flock: BOOL) -> windows::core::Result<()> {
            if flock.as_bool() {
                DLL_REF_COUNT.fetch_add(1, Ordering::Relaxed);
            } else {
                DLL_REF_COUNT.fetch_sub(1, Ordering::Relaxed);
            }
            Ok(())
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn DllGetClassObject(
        rclsid: *const GUID,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> HRESULT {
        if rclsid.is_null() || riid.is_null() || ppv.is_null() {
            return E_POINTER;
        }
        // SAFETY: ppv is non-null.
        unsafe { *ppv = std::ptr::null_mut() };
        let is_arke = host_is_arke_exe();
        // SAFETY: rclsid is non-null.
        let clsid = unsafe { *rclsid };
        let clsid_label = if clsid == FileOpenDialog {
            "FileOpenDialog"
        } else if clsid == FileSaveDialog {
            "FileSaveDialog"
        } else {
            "Other"
        };
        diag_log(
            "DllGetClassObject",
            &format!("clsid={clsid_label} ({clsid:?}) host_is_arke={is_arke}"),
        );
        if is_arke {
            return system_comdlg_get_class_object(rclsid, riid, ppv);
        }
        let is_save = if clsid == FileOpenDialog {
            false
        } else if clsid == FileSaveDialog {
            true
        } else {
            return CLASS_E_CLASSNOTAVAILABLE;
        };
        let factory: IClassFactory = DialogFactory { is_save }.into();
        // SAFETY: riid and ppv are valid COM pointers.
        unsafe { factory.query(riid, ppv) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
        if DLL_REF_COUNT.load(Ordering::Relaxed) == 0 {
            S_OK
        } else {
            S_FALSE
        }
    }
}

#[cfg(windows)]
pub use win::{DllCanUnloadNow, DllGetClassObject};

#[cfg(test)]
mod tests {
    use super::{
        BrowseDialogReply, BrowseDialogRequest, BrowseMode, FileFilter, append_save_extension,
        filter_index_to_1based, is_on_file_ok_veto, normalize_win_path_str,
        parse_filter_extensions, resolve_child_reply, should_notify_type_change,
        split_initial_file_name,
    };
    use std::path::PathBuf;

    #[test]
    fn parses_comdlg_filter_specs() {
        assert_eq!(parse_filter_extensions("*.pdf"), vec!["pdf"]);
        assert_eq!(
            parse_filter_extensions("*.png;*.jpg;*.jpeg"),
            vec!["png", "jpg", "jpeg"]
        );
        assert_eq!(parse_filter_extensions("*.*"), vec!["*"]);
    }

    #[test]
    fn splits_initial_file_name_paths() {
        assert_eq!(split_initial_file_name(None), (None, None));
        assert_eq!(split_initial_file_name(Some("  \"\"  ")), (None, None));
        assert_eq!(
            split_initial_file_name(Some("report.pdf")),
            (None, Some("report.pdf".to_owned()))
        );
        assert_eq!(
            split_initial_file_name(Some(r"D:\OldFolder\file.mp4")),
            (
                Some(PathBuf::from(r"D:\OldFolder")),
                Some("file.mp4".to_owned())
            )
        );
        assert_eq!(
            split_initial_file_name(Some(r#"  "D:/Zalo/notes.txt"  "#)),
            (Some(PathBuf::from("D:/Zalo")), Some("notes.txt".to_owned()))
        );
        assert_eq!(
            split_initial_file_name(Some(r"D:\file.mp4")),
            (Some(PathBuf::from(r"D:\")), Some("file.mp4".to_owned()))
        );
        assert_eq!(
            split_initial_file_name(Some(r"D:\OldFolder\")),
            (Some(PathBuf::from(r"D:\OldFolder")), None)
        );
    }

    #[test]
    fn normalizes_win_paths() {
        assert_eq!(
            normalize_win_path_str("D:/Docs/report.pdf "),
            r"D:\Docs\report.pdf"
        );
        assert_eq!(
            normalize_win_path_str(r"\\?\D:\Docs\report.pdf..."),
            r"D:\Docs\report.pdf"
        );
        assert_eq!(
            normalize_win_path_str(r"\\?\UNC\server\share\file.txt"),
            r"\\server\share\file.txt"
        );
        let long = format!(r"\\?\D:\{}", "a".repeat(260));
        assert_eq!(normalize_win_path_str(&long), long);
        assert_eq!(normalize_win_path_str(r"D:\"), r"D:\");
    }

    #[test]
    fn append_save_extension_preserves_dotted_names() {
        let mut dotted = PathBuf::from("Bao_cao_28.12");
        append_save_extension(&mut dotted, "pdf");
        assert_eq!(dotted, PathBuf::from("Bao_cao_28.12.pdf"));

        let mut signed = PathBuf::from("167.20261217_KH_ngay_23.12.2026_-_final-signed");
        append_save_extension(&mut signed, ".pdf");
        assert_eq!(
            signed,
            PathBuf::from("167.20261217_KH_ngay_23.12.2026_-_final-signed.pdf")
        );

        let mut real_ext = PathBuf::from("report.PDF");
        append_save_extension(&mut real_ext, "docx");
        assert_eq!(real_ext, PathBuf::from("report.PDF"));
    }

    #[test]
    fn request_and_reply_roundtrip() -> Result<(), serde_json::Error> {
        let req = BrowseDialogRequest {
            mode: BrowseMode::Save,
            title: Some("Save As".to_owned()),
            initial_dir: Some(PathBuf::from(r"D:\Zalo")),
            default_name: Some("doc.pdf".to_owned()),
            default_extension: Some("pdf".to_owned()),
            filters: vec![FileFilter {
                name: "PDF".to_owned(),
                extensions: vec!["pdf".to_owned()],
            }],
            filter_index: 2,
        };
        let json = serde_json::to_string(&req)?;
        let back: BrowseDialogRequest = serde_json::from_str(&json)?;
        assert_eq!(back.mode, BrowseMode::Save);
        assert_eq!(back.default_name.as_deref(), Some("doc.pdf"));
        assert_eq!(back.filter_index, 2);

        let reply = BrowseDialogReply {
            paths: Some(vec![PathBuf::from(r"D:\Zalo\out.pdf")]),
            filter_index: 0,
        };
        let rjson = serde_json::to_string(&reply)?;
        let rback: BrowseDialogReply = serde_json::from_str(&rjson)?;
        assert_eq!(rback, reply);
        Ok(())
    }

    #[test]
    fn on_file_ok_veto_only_triggers_on_s_false() {
        assert!(!is_on_file_ok_veto(0x0000_0000)); // S_OK
        assert!(is_on_file_ok_veto(0x0000_0001)); // S_FALSE
        assert!(!is_on_file_ok_veto(0x8000_4001_u32.cast_signed())); // E_NOTIMPL (Brave/Chromium)
        assert!(!is_on_file_ok_veto(0x8000_4005_u32.cast_signed())); // E_FAIL
    }

    #[test]
    fn resolve_child_reply_keeps_valid_json_on_teardown_crash() -> Result<(), String> {
        let json = r#"{"paths":["D:\\Downloads\\test.pdf"],"filter_index":0}"#;
        let (reply, warn) = resolve_child_reply(json, false, "exit code: 0xc0000409")?;
        assert_eq!(
            reply.paths,
            Some(vec![PathBuf::from(r"D:\Downloads\test.pdf")])
        );
        assert!(warn.is_some());

        let (reply_ok, warn_ok) = resolve_child_reply(json, true, "exit code: 0")?;
        assert_eq!(reply_ok, reply);
        assert!(warn_ok.is_none());

        assert_eq!(
            resolve_child_reply("", false, "exit code: 0xc0000409"),
            Err("exit_status(exit code: 0xc0000409)".to_owned())
        );
        assert!(
            resolve_child_reply("", true, "exit code: 0")
                .is_err_and(|e| e.starts_with("bad_json("))
        );
        Ok(())
    }

    #[test]
    fn type_change_and_1based_filter_index() {
        assert!(!should_notify_type_change(0, 0));
        assert!(should_notify_type_change(0, 12));
        assert_eq!(filter_index_to_1based(0), 1);
        assert_eq!(filter_index_to_1based(12), 13);
        assert_eq!(filter_index_to_1based(usize::MAX), u32::MAX);
    }
}
