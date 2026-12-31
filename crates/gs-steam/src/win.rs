//! Loading `steamclient64.dll`, and where Steam is installed.

use std::ffi::{c_void, CStr, OsString};
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::{Path, PathBuf};

use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH,
};
use windows_sys::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// The libraries that it needs itself (tier0_s64.dll, vstdlib_s64.dll) are looked for in its
/// own folder, which the flag does for a full path only.
pub(crate) fn load(path: &Path) -> Result<*mut c_void, String> {
    let full = std::path::absolute(path).map_err(|e| e.to_string())?;
    let name = wide(full.as_os_str());
    // SAFETY: `name` ends in a NUL. Loading runs the library's own start code, which is what
    // the owner asked for by putting it there.
    let handle = unsafe {
        LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    if handle.is_null() {
        let why = std::io::Error::last_os_error();
        return Err(format!("it cannot be loaded: {why}"));
    }
    Ok(handle)
}

/// # Safety
/// `handle` must come from `load`.
pub(crate) unsafe fn address(handle: *mut c_void, name: &CStr) -> *mut c_void {
    // SAFETY: by the caller, a live library; `name` ends in a NUL.
    let found = unsafe { GetProcAddress(handle, name.as_ptr().cast()) };
    found.map_or(std::ptr::null_mut(), |f| f as *mut c_void)
}

fn registry(root: HKEY, key: &str, value: &str) -> Option<PathBuf> {
    let (key, value) = (wide(key.as_ref()), wide(value.as_ref()));
    let mut text = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&text) as u32;
    // SAFETY: both names end in a NUL, and `text` has the `bytes` that the call is told.
    let error = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    let end = text.iter().position(|&c| c == 0).unwrap_or(0);
    (error == 0 && end > 0).then(|| OsString::from_wide(&text[..end]).into())
}

/// The folders of Steam that the registry names.
pub(crate) fn steam_folders() -> impl Iterator<Item = PathBuf> {
    [
        registry(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        registry(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Valve\Steam",
            "InstallPath",
        ),
    ]
    .into_iter()
    .flatten()
}
