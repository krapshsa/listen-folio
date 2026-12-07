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
