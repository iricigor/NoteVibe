//! Per-user file-handler registration. Windows owns the user's default-app choice.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegCreateKeyExW, RegSetValueExW,
};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn entries(exe: &Path) -> Vec<(String, String, Vec<u16>)> {
    let mut command = wide("\"");
    command.pop();
    command.extend(exe.as_os_str().encode_wide());
    command.extend("\" \"%1\"".encode_utf16().chain(Some(0)));
    let mut icon = wide("\"");
    icon.pop();
    icon.extend(exe.as_os_str().encode_wide());
    icon.extend("\",0".encode_utf16().chain(Some(0)));
    let mut entries = vec![
        (r"Software\Classes\NoteVibe.Document".into(), String::new(), wide("NoteVibe document")),
        (r"Software\Classes\NoteVibe.Document\DefaultIcon".into(), String::new(), icon),
        (r"Software\Classes\NoteVibe.Document\shell\open\command".into(), String::new(), command),
        (r"Software\NoteVibe\Capabilities".into(), "ApplicationName".into(), wide("NoteVibe")),
        (r"Software\NoteVibe\Capabilities".into(), "ApplicationDescription".into(), wide("Plain text and Markdown notes")),
        (r"Software\RegisteredApplications".into(), "NoteVibe".into(), wide(r"Software\NoteVibe\Capabilities")),
    ];
    for extension in [".txt", ".md"] {
        entries.push((
            r"Software\NoteVibe\Capabilities\FileAssociations".into(),
            extension.into(),
            wide("NoteVibe.Document"),
        ));
        entries.push((
            format!(r"Software\Classes\{extension}\OpenWithProgids"),
            "NoteVibe.Document".into(),
            wide(""),
        ));
    }
    entries
}

fn set_value(key: &str, name: &str, value: &[u16]) -> Result<(), String> {
    let key_name = wide(key);
    let name = wide(name);
    let mut handle = ptr::null_mut();
    // SAFETY: Strings are terminated and the output handle lives until RegCloseKey below.
    let result = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER, key_name.as_ptr(), 0, ptr::null(), 0, KEY_SET_VALUE,
            ptr::null(), &mut handle, ptr::null_mut(),
        )
    };
    if result != 0 {
        return Err(format!("Could not register {key}: {}", std::io::Error::from_raw_os_error(result as i32)));
    }
    // SAFETY: The handle is valid; the buffer contains the specified number of bytes.
    let result = unsafe {
        RegSetValueExW(handle, name.as_ptr(), 0, REG_SZ, value.as_ptr().cast(), std::mem::size_of_val(value) as u32)
    };
    // SAFETY: This handle was opened above and is no longer used.
    unsafe { RegCloseKey(handle) };
    if result != 0 {
        return Err(format!("Could not register {key}: {}", std::io::Error::from_raw_os_error(result as i32)));
    }
    Ok(())
}

pub fn open_default_apps() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| format!("Could not locate NoteVibe: {error}"))?;
    for (key, name, value) in entries(&exe) {
        set_value(&key, &name, &value)?;
    }
    // SAFETY: Association-change notifications do not use item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, ptr::null(), ptr::null()) };
    let verb = wide("open");
    let uri = wide("ms-settings:defaultapps?registeredAppUser=NoteVibe");
    // SAFETY: The verb and URI are terminated; optional parameters are null.
    let result = unsafe {
        ShellExecuteW(ptr::null_mut(), verb.as_ptr(), uri.as_ptr(), ptr::null(), ptr::null(), SW_SHOWNORMAL)
    } as isize;
    if result <= 32 {
        return Err(format!("Could not open Windows Default apps (ShellExecute error {result})."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_both_extensions_without_overwriting_windows_defaults() {
        let entries = entries(Path::new(r"C:\Notes and writing\NoteVibe.exe"));
        for extension in [".txt", ".md"] {
            assert!(entries.iter().any(|(key, name, value)| {
                key == r"Software\NoteVibe\Capabilities\FileAssociations"
                    && name == extension && *value == wide("NoteVibe.Document")
            }));
            assert!(entries.iter().any(|(key, name, _)| {
                *key == format!(r"Software\Classes\{extension}\OpenWithProgids")
                    && name == "NoteVibe.Document"
            }));
        }
        assert!(!entries.iter().any(|(key, name, _)| key.contains("UserChoice")
            || (name.is_empty() && [r"Software\Classes\.txt", r"Software\Classes\.md"].contains(&key.as_str()))));
        let (_, _, command) = entries.iter().find(|(key, _, _)| key.ends_with(r"\shell\open\command")).unwrap();
        assert_eq!(*command, wide(r#""C:\Notes and writing\NoteVibe.exe" "%1""#));
    }
}
