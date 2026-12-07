use crate::i18n::{Locale, Text};
use std::{ptr, time::Duration};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};

// Seconds between Windows FILETIME epoch (1601-01-01) and Unix epoch (1970-01-01).
const UNIX_TO_WINDOWS_EPOCH_SECS: u64 = 11_644_473_600;
const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;

pub(super) fn format_creation_time(created_at: Duration, locale: Locale) -> String {
    let Some(local) = local_date_time(created_at.as_secs()) else {
        return locale.text(Text::UnknownTime).to_owned();
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
    )
}

fn local_date_time(seconds: u64) -> Option<SYSTEMTIME> {
    let ticks = seconds
        .checked_add(UNIX_TO_WINDOWS_EPOCH_SECS)?
        .checked_mul(FILETIME_TICKS_PER_SEC)?;
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: `file_time`, `utc`, and `local` are valid stack structs; NULL timezone uses system local TZ.
    let converted = unsafe {
        FileTimeToSystemTime(&file_time, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(ptr::null(), &utc, &mut local) != 0
    };
    converted.then_some(local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_valid_timestamps_and_rejects_overflow() {
        let formatted =
            format_creation_time(Duration::from_secs(1_735_689_600), Locale::default());
        assert_eq!(formatted.len(), 16);
        assert_eq!(&formatted[4..5], "-");
        assert_eq!(&formatted[7..8], "-");
        assert_eq!(&formatted[10..11], " ");
        assert_eq!(&formatted[13..14], ":");
        assert!(local_date_time(u64::MAX).is_none());
    }
}
