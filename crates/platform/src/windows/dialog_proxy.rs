//! Registers and unregisters `arke-dialog-proxy.dll` as the per-user (`HKCU`) In-Process COM
//! server for `CLSID_FileOpenDialog` and `CLSID_FileSaveDialog` (Experimental).

use std::path::{Path, PathBuf};

use arke_core::folder_handler::{CLASSES, Error, RegValue, Registry};

use super::registry::UserRegistry;

/// File name of the 64-bit COM proxy DLL deployed beside `arke.exe`.
pub const DLL_NAME: &str = "arke-dialog-proxy.dll";
/// File name of the 32-bit (WOW64) COM proxy DLL deployed beside `arke.exe`.
pub const DLL_NAME_X86: &str = "arke-dialog-proxy-x86.dll";

const CLSID_FILE_OPEN_DIALOG: &str = "{DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}";
const CLSID_FILE_SAVE_DIALOG: &str = "{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}";

const DIALOG_CLSIDS: [&str; 2] = [CLSID_FILE_OPEN_DIALOG, CLSID_FILE_SAVE_DIALOG];

fn clsid_key(clsid: &str) -> String {
    format!(r"{CLASSES}\CLSID\{clsid}")
}

fn inproc_key(clsid: &str) -> String {
    format!(r"{CLASSES}\CLSID\{clsid}\InprocServer32")
}

fn wow64_clsid_key(clsid: &str) -> String {
    format!(r"{CLASSES}\WOW6432Node\CLSID\{clsid}")
}

fn wow64_inproc_key(clsid: &str) -> String {
    format!(r"{CLASSES}\WOW6432Node\CLSID\{clsid}\InprocServer32")
}

/// Path where `arke-dialog-proxy.dll` is expected (next to the running `arke.exe`).
pub fn dll_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(DLL_NAME))
}

/// Path where `arke-dialog-proxy-x86.dll` is expected (next to the running `arke.exe`).
pub fn dll_path_x86() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(DLL_NAME_X86))
}

/// Whether `arke-dialog-proxy.dll` exists beside `arke.exe`.
pub fn available() -> bool {
    dll_path().is_some_and(|p| p.is_file())
}

/// Whether `HKCU` currently points `FileOpenDialog` and `FileSaveDialog` at our DLL(s).
pub fn is_registered() -> bool {
    let Some(dll) = dll_path() else {
        return false;
    };
    let dll_x86 = dll_path_x86().filter(|p| p.is_file());
    is_registered_in(&UserRegistry, &dll, dll_x86.as_deref())
}

/// Registers `arke-dialog-proxy.dll` (and `arke-dialog-proxy-x86.dll` when present) under `HKCU`.
pub fn register() -> Result<(), Error> {
    let Some(dll) = dll_path() else {
        return Err(Error::Registry("cannot resolve arke.exe folder".to_owned()));
    };
    if !dll.is_file() {
        return Err(Error::Registry(format!(
            "missing {} beside arke.exe",
            dll.display()
        )));
    }
    let dll_x86 = dll_path_x86().filter(|p| p.is_file());
    register_in(&UserRegistry, &dll, dll_x86.as_deref())
}

/// Removes the `HKCU` COM hijacking keys (64-bit and WOW6432Node) so Windows falls back to its
/// built-in dialogs.
pub fn unregister() -> Result<(), Error> {
    unregister_in(&UserRegistry)
}

fn key_points_to(reg: &dyn Registry, key: &str, expected: &str) -> bool {
    matches!(
        reg.read(key, ""),
        Ok(Some(v)) if v.as_sz().is_some_and(|s| s.eq_ignore_ascii_case(expected))
    )
}

pub fn is_registered_in(reg: &dyn Registry, dll: &Path, dll_x86: Option<&Path>) -> bool {
    let expected = dll.to_string_lossy();
    let x64_ok = DIALOG_CLSIDS
        .iter()
        .all(|clsid| key_points_to(reg, &inproc_key(clsid), &expected));
    if !x64_ok {
        return false;
    }
    if let Some(x86) = dll_x86 {
        let expected_x86 = x86.to_string_lossy();
        return DIALOG_CLSIDS
            .iter()
            .all(|clsid| key_points_to(reg, &wow64_inproc_key(clsid), &expected_x86));
    }
    true
}

pub fn register_in(reg: &dyn Registry, dll: &Path, dll_x86: Option<&Path>) -> Result<(), Error> {
    let dll_str = dll.to_string_lossy();
    for clsid in DIALOG_CLSIDS {
        let key = inproc_key(clsid);
        reg.write(&key, "", &RegValue::sz(&dll_str))?;
        reg.write(&key, "ThreadingModel", &RegValue::sz("Apartment"))?;
    }
    if let Some(x86) = dll_x86 {
        let x86_str = x86.to_string_lossy();
        for clsid in DIALOG_CLSIDS {
            let key = wow64_inproc_key(clsid);
            reg.write(&key, "", &RegValue::sz(&x86_str))?;
            reg.write(&key, "ThreadingModel", &RegValue::sz("Apartment"))?;
        }
    }
    Ok(())
}

pub fn unregister_in(reg: &dyn Registry) -> Result<(), Error> {
    for clsid in DIALOG_CLSIDS {
        for (inproc, root) in [
            (inproc_key(clsid), clsid_key(clsid)),
            (wow64_inproc_key(clsid), wow64_clsid_key(clsid)),
        ] {
            reg.delete_value(&inproc, "")?;
            reg.delete_value(&inproc, "ThreadingModel")?;
            let _ = reg.delete_key_if_empty(&inproc)?;
            let _ = reg.delete_key_if_empty(&root)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct MemRegistry(RefCell<BTreeMap<(String, String), RegValue>>);

    impl Registry for MemRegistry {
        fn read(&self, key: &str, value: &str) -> Result<Option<RegValue>, Error> {
            Ok(self
                .0
                .borrow()
                .get(&(key.to_owned(), value.to_owned()))
                .cloned())
        }

        fn key_exists(&self, key: &str) -> Result<bool, Error> {
            let prefix = format!(r"{key}\");
            Ok(self
                .0
                .borrow()
                .keys()
                .any(|(k, _)| k == key || k.starts_with(&prefix)))
        }

        fn write(&self, key: &str, value: &str, data: &RegValue) -> Result<(), Error> {
            self.0
                .borrow_mut()
                .insert((key.to_owned(), value.to_owned()), data.clone());
            Ok(())
        }

        fn delete_value(&self, key: &str, value: &str) -> Result<(), Error> {
            self.0
                .borrow_mut()
                .remove(&(key.to_owned(), value.to_owned()));
            Ok(())
        }

        fn delete_key_if_empty(&self, key: &str) -> Result<bool, Error> {
            let prefix = format!(r"{key}\");
            let has_any = self
                .0
                .borrow()
                .keys()
                .any(|(k, _)| k == key || k.starts_with(&prefix));
            Ok(!has_any)
        }
    }

    #[test]
    fn register_and_unregister_roundtrip() {
        let reg = MemRegistry::default();
        let dll = Path::new(r"C:\Program Files\ArchasFileManager\arke-dialog-proxy.dll");
        let dll_x86 = Path::new(r"C:\Program Files\ArchasFileManager\arke-dialog-proxy-x86.dll");
        assert!(!is_registered_in(&reg, dll, None));
        register_in(&reg, dll, None).unwrap();
        assert!(is_registered_in(&reg, dll, None));
        assert!(!is_registered_in(&reg, dll, Some(dll_x86)));
        register_in(&reg, dll, Some(dll_x86)).unwrap();
        assert!(is_registered_in(&reg, dll, Some(dll_x86)));
        assert_eq!(
            reg.read(&inproc_key(CLSID_FILE_OPEN_DIALOG), "ThreadingModel")
                .unwrap(),
            Some(RegValue::String("Apartment".to_owned()))
        );
        assert_eq!(
            reg.read(&wow64_inproc_key(CLSID_FILE_SAVE_DIALOG), "ThreadingModel")
                .unwrap(),
            Some(RegValue::String("Apartment".to_owned()))
        );
        unregister_in(&reg).unwrap();
        assert!(!is_registered_in(&reg, dll, Some(dll_x86)));
        assert!(!reg.key_exists(&clsid_key(CLSID_FILE_OPEN_DIALOG)).unwrap());
        assert!(!reg.key_exists(&clsid_key(CLSID_FILE_SAVE_DIALOG)).unwrap());
        assert!(
            !reg.key_exists(&wow64_clsid_key(CLSID_FILE_OPEN_DIALOG))
                .unwrap()
        );
        assert!(
            !reg.key_exists(&wow64_clsid_key(CLSID_FILE_SAVE_DIALOG))
                .unwrap()
        );
    }
}
