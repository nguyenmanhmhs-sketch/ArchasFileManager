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
    filters: Vec<FileFilter>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BrowseDialogReply {
    paths: Option<Vec<PathBuf>>,
    filter_index: usize,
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
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use parking_lot::Mutex;
    use windows::Win32::Foundation::{
        BOOL, CLASS_E_CLASSNOTAVAILABLE, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER,
        ERROR_CANCELLED, HWND, MAX_PATH, S_FALSE, S_OK,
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
        CLSID_FileOpenDialog, CLSID_FileSaveDialog, FDAP, FDE_OVERWRITE_RESPONSE,
        FDE_SHAREVIOLATION_RESPONSE, FILEOPENDIALOGOPTIONS, FOS_ALLOWMULTISELECT, FOS_PICKFOLDERS,
        IFileDialog, IFileDialog_Impl, IFileDialogEvents, IFileOpenDialog, IFileOpenDialog_Impl,
        IFileSaveDialog, IFileSaveDialog_Impl, IFileSystemBindData, IFileSystemBindData_Impl,
        IModalWindow, IModalWindow_Impl, IShellItem, IShellItemArray, IShellItemFilter,
        PropertiesSystem::IPropertyStore, PropertiesSystem::IPropertyStoreChangeArray,
        SHCreateItemFromParsingName, SHCreateShellItemArrayFromIDLists, SHGetIDListFromObject,
        SIGDN_FILESYSPATH, STR_FILE_SYS_BIND_DATA,
    };
    use windows::core::{
        GUID, HRESULT, HSTRING, IUnknown, Interface as _, PCWSTR, PWSTR, Ref, implement,
    };

    use super::{
        BrowseDialogReply, BrowseDialogRequest, BrowseMode, FileFilter, parse_filter_extensions,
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

    fn path_to_shell_item(path: &Path) -> windows::core::Result<IShellItem> {
        let wide = HSTRING::from(path.as_os_str());
        // SAFETY: SHCreateItemFromParsingName succeeds for existing paths.
        if let Ok(item) = unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(&wide, None) } {
            return Ok(item);
        }
        // For non-existent Save As paths, pass a bind context with FILE_ATTRIBUTE_NORMAL.
        let mut fd = WIN32_FIND_DATAW::default();
        fd.dwFileAttributes = FILE_ATTRIBUTE_NORMAL.0;
        let bind_data: IFileSystemBindData = FileSystemBindData(Mutex::new(fd)).into();
        // SAFETY: CreateBindCtx and RegisterObjectParam create a standard Win32 bind context.
        unsafe {
            let ctx: IBindCtx = CreateBindCtx(0)?;
            ctx.RegisterObjectParam(STR_FILE_SYS_BIND_DATA, &bind_data)?;
            SHCreateItemFromParsingName(&wide, &ctx)
        }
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

    fn host_is_arke_exe() -> bool {
        let mut buf = vec![0u16; MAX_PATH as usize];
        // SAFETY: None queries the current process executable path.
        let len = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
        if len == 0 {
            return false;
        }
        let exe = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        exe.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("arke.exe"))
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
            CLSID_FileSaveDialog
        } else {
            CLSID_FileOpenDialog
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
            BrowseDialogRequest {
                mode: self.mode(),
                title: self.title.clone(),
                initial_dir: self
                    .initial_folder
                    .clone()
                    .or_else(|| self.default_folder.clone()),
                default_name: self.file_name.clone(),
                filters,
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

    fn run_arke_browse_dialog(req: &BrowseDialogRequest) -> Option<BrowseDialogReply> {
        let exe = current_dll_dir()?.join("arke.exe");
        if !exe.is_file() {
            return None;
        }
        let json = serde_json::to_string(req).ok()?;
        let mut child = Command::new(exe)
            .arg("--browse-dialog")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{json}");
        }
        let mut line = String::new();
        if let Some(stdout) = child.stdout.take() {
            let _ = BufReader::new(stdout).read_line(&mut line);
        }
        let status = child.wait().ok()?;
        if !status.success() {
            return None;
        }
        serde_json::from_str::<BrowseDialogReply>(line.trim()).ok()
    }

    #[implement(IModalWindow, IFileDialog, IFileOpenDialog, IFileSaveDialog)]
    struct ProxyFileDialog {
        state: Mutex<DialogState>,
    }

    impl ProxyFileDialog {
        fn new(is_save: bool) -> Self {
            DLL_REF_COUNT.fetch_add(1, Ordering::Relaxed);
            Self {
                state: Mutex::new(DialogState {
                    is_save,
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
            if let Some(reply) = run_arke_browse_dialog(&req) {
                let mut st = self.state.lock();
                st.selected_filter_index = reply.filter_index;
                return match reply.paths {
                    Some(paths) if !paths.is_empty() => {
                        st.results = paths;
                        Ok(())
                    }
                    _ => Err(ERROR_CANCELLED.into()),
                };
            }
            // Fallback to native System32 comdlg32.dll if arke.exe cannot be spawned.
            let is_save = self.state.lock().is_save;
            let inner = create_system_dialog(is_save)?;
            self.state.lock().replay_onto(&inner);
            // SAFETY: inner is a valid native IFileDialog.
            let res = unsafe { inner.Show(hwndowner) };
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
            self.state.lock().file_type_index = ifiletype;
            Ok(())
        }

        fn GetFileTypeIndex(&self) -> windows::core::Result<u32> {
            let st = self.state.lock();
            if let Some(inner) = &st.fallback_inner {
                // SAFETY: inner is a valid native IFileDialog.
                return unsafe { inner.GetFileTypeIndex() };
            }
            Ok((st.selected_filter_index + 1) as u32)
        }

        fn Advise(&self, _: Ref<'_, IFileDialogEvents>) -> windows::core::Result<u32> {
            Ok(1)
        }

        fn Unadvise(&self, _: u32) -> windows::core::Result<()> {
            Ok(())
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
            Err(E_NOTIMPL.into())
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
            path_to_shell_item(first)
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
                if let Ok(item) = path_to_shell_item(path) {
                    // SAFETY: SHGetIDListFromObject allocates a PIDL freed with CoTaskMemFree below.
                    if let Ok(pidl) = unsafe { SHGetIDListFromObject(&item) } {
                        pidls.push(pidl as *const ITEMIDLIST);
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
            unsafe { obj.query(riid, ppvobject) }.ok()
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
        if host_is_arke_exe() {
            return system_comdlg_get_class_object(rclsid, riid, ppv);
        }
        // SAFETY: rclsid is non-null.
        let clsid = unsafe { *rclsid };
        let is_save = if clsid == CLSID_FileOpenDialog {
            false
        } else if clsid == CLSID_FileSaveDialog {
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
        BrowseDialogReply, BrowseDialogRequest, BrowseMode, FileFilter, parse_filter_extensions,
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
    fn request_and_reply_roundtrip() -> Result<(), serde_json::Error> {
        let req = BrowseDialogRequest {
            mode: BrowseMode::Save,
            title: Some("Save As".to_owned()),
            initial_dir: Some(PathBuf::from(r"D:\Zalo")),
            default_name: Some("doc.pdf".to_owned()),
            filters: vec![FileFilter {
                name: "PDF".to_owned(),
                extensions: vec!["pdf".to_owned()],
            }],
        };
        let json = serde_json::to_string(&req)?;
        let back: BrowseDialogRequest = serde_json::from_str(&json)?;
        assert_eq!(back.mode, BrowseMode::Save);
        assert_eq!(back.default_name.as_deref(), Some("doc.pdf"));

        let reply = BrowseDialogReply {
            paths: Some(vec![PathBuf::from(r"D:\Zalo\out.pdf")]),
            filter_index: 0,
        };
        let rjson = serde_json::to_string(&reply)?;
        let rback: BrowseDialogReply = serde_json::from_str(&rjson)?;
        assert_eq!(rback, reply);
        Ok(())
    }
}
