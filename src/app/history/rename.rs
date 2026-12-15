use crate::i18n::Text;
use anyhow::{Result, ensure};
use icu_normalizer::ComposingNormalizer;
use std::{io, path::Path};

pub(super) struct Title(pub(super) String);

impl Title {
    pub(super) fn normalize(input: &str) -> Result<Self> {
        let input = ComposingNormalizer::new_nfc().normalize(input);
        let cleaned = input.replace(
            |ch: char| ch.is_control() || "<>:\"/\\|?*".contains(ch),
            " ",
        );
        let name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = name.trim_matches([' ', '.']);
        ensure!(!name.is_empty(), Text::InvalidName);
        let name = if reserved_device_name(name) {
            format!("_{name}")
        } else {
            name.to_owned()
        };
        ensure!(name.len() <= 240, Text::NameTooLong);
        Ok(Self(name))
    }
}

pub(in crate::app) fn reserved_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let uppercase = stem.to_ascii_uppercase();
    matches!(
        uppercase.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || uppercase
        .strip_prefix("COM")
        .or_else(|| uppercase.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn folder_has_title(folder: &Path, title: &str) -> bool {
    folder
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| ComposingNormalizer::new_nfc().normalize(name) == title)
}

pub(super) fn move_folder(source: &Path, destination: &Path) -> io::Result<()> {
    use std::{ffi::OsStr, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;

    let wide = |path: &OsStr| path.encode_wide().chain([0]).collect::<Vec<_>>();
    let source = wide(source.as_os_str());
    let destination = wide(destination.as_os_str());
    // SAFETY: Both paths are NUL-terminated UTF-16 buffers valid for the call.
    if unsafe { MoveFileW(source.as_ptr(), destination.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_path_syntax_and_normalizes_unicode() -> Result<()> {
        let title = Title::normalize("  ../  Cafe\u{301} \\ 會議:*?\n  記錄 .  ")?;
        assert_eq!(title.0, "Café 會議 記錄");
        Ok(())
    }

    #[test]
    fn prefixes_reserved_windows_names_even_with_extensions() -> Result<()> {
        for name in ["con.txt", "COM¹", "Lpt9 .log", "NUL", "CONOUT$"] {
            assert_eq!(Title::normalize(name)?.0, format!("_{name}"));
        }
        Ok(())
    }

    #[test]
    fn rejects_empty_and_overlong_names_after_normalization() {
        for input in ["   ", ".. / \\ :*? ", "\0"] {
            assert!(Title::normalize(input).is_err());
        }
        assert!(Title::normalize(&"名".repeat(81)).is_err());
        assert!(Title::normalize(&"名".repeat(80)).is_ok());
    }
}
