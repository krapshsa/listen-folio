use std::{io, path::PathBuf};

pub(crate) const NAME: &str = "ListenFolio";
pub(crate) const SLUG: &str = env!("CARGO_PKG_NAME");

pub(crate) fn executable_dir() -> io::Result<PathBuf> {
    let mut path = std::env::current_exe()?;
    if !path.pop() {
        return Err(io::Error::other("找不到 ListenFolio 執行檔所在資料夾"));
    }
    Ok(path)
}

pub(crate) fn data_dir() -> io::Result<PathBuf> {
    Ok(executable_dir()?.join("data"))
}

pub(crate) fn config_dir() -> io::Result<PathBuf> {
    Ok(data_dir()?.join("config"))
}

pub(crate) fn tools_dir() -> io::Result<PathBuf> {
    Ok(data_dir()?.join("tools"))
}

pub(crate) fn dictionaries_dir() -> io::Result<PathBuf> {
    Ok(data_dir()?.join("dictionaries"))
}

struct CoTaskMemPath(*mut u16);

impl Drop for CoTaskMemPath {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Pointer was allocated by `SHGetKnownFolderPath` and is freed once here.
            unsafe {
                windows_sys::Win32::System::Com::CoTaskMemFree(self.0.cast());
            }
        }
    }
}

pub(crate) fn downloads_dir() -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, ptr};
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};

    let mut raw = ptr::null_mut();
    // SAFETY: `FOLDERID_Downloads` is a valid static GUID and `raw` is a valid out-pointer.
    let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_Downloads, 0, ptr::null_mut(), &mut raw) };
    let owned = CoTaskMemPath(raw);
    if hr < 0 || owned.0.is_null() {
        return None;
    }
    // SAFETY: `SHGetKnownFolderPath` returns a NUL-terminated UTF-16 buffer valid until freed.
    let wide = unsafe {
        let mut len = 0usize;
        while *owned.0.add(len) != 0 {
            len += 1;
        }
        std::slice::from_raw_parts(owned.0, len)
    };
    (!wide.is_empty()).then(|| PathBuf::from(OsString::from_wide(wide)))
}

#[cfg(test)]
mod tests {
    use super::downloads_dir;

    #[test]
    fn resolves_windows_downloads_directory() {
        let dir = downloads_dir().expect("Downloads known folder should resolve on Windows");
        assert!(!dir.as_os_str().is_empty());
    }
}
