use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(crate) const NAME: &str = "ListenFolio";
pub(crate) const SLUG: &str = env!("CARGO_PKG_NAME");

pub(crate) fn executable_dir() -> io::Result<PathBuf> {
    let mut path = std::env::current_exe()?;
    if !path.pop() {
        return Err(io::Error::other(
            "Could not locate the ListenFolio executable directory",
        ));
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

pub(crate) fn updates_dir() -> io::Result<PathBuf> {
    Ok(data_dir()?.join("updates"))
}

pub(crate) fn read_config(name: &str) -> io::Result<Option<String>> {
    read_config_in(&config_dir()?, name)
}

pub(crate) fn read_config_in(directory: &Path, name: &str) -> io::Result<Option<String>> {
    match fs::read_to_string(directory.join(name)) {
        Ok(contents) => Ok(Some(contents)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn write_config(name: &str, contents: &str) -> io::Result<()> {
    write_atomic(&config_dir()?.join(name), contents.as_bytes())
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_staged(path, bytes)?
        .persist(path)
        .map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn write_atomic_noclobber(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_staged(path, bytes)?
        .persist_noclobber(path)
        .map_err(|error| error.error)?;
    Ok(())
}

fn write_staged(path: &Path, bytes: &[u8]) -> io::Result<tempfile::NamedTempFile> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    Ok(file)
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
