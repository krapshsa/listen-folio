use crate::i18n::{Locale, Text};
use std::time::Duration;

pub(super) fn format_creation_time(created_at: Duration, locale: Locale) -> String {
    let Some(local) = local_date_time(created_at.as_secs()) else {
        return locale.text(Text::UnknownTime).to_owned();
    };
    let Some(year) = local.tm_year.checked_add(1900) else {
        return locale.text(Text::UnknownTime).to_owned();
    };
    let month = local.tm_mon + 1;
    let day = local.tm_mday;
    let hour = local.tm_hour;
    let minute = local.tm_min;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn local_date_time(seconds: u64) -> Option<libc::tm> {
    let seconds = libc::time_t::try_from(seconds).ok()?;
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    // localtime_s initializes the caller's buffer on success.
    unsafe {
        let converted = libc::localtime_s(local.as_mut_ptr(), &seconds) == 0;
        converted.then(|| local.assume_init())
    }
}
