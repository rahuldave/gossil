//! Read the `--date-override` of a command that writes a check-in or a control artifact.
//!
//! A command may leave the option out. Without it, or with `now`, the date is the time
//! of the clock in UTC, to the millisecond. When the clock does not pass the newest date
//! of the repository, the write transaction of the command moves the date to one
//! millisecond after that date, through [`crate::date_option::after_newest`]. A date in
//! the native grammar, `YYYY-MM-DDTHH:MM:SS[.fraction][Z]`, passes unchanged. A space
//! in place of the `T`, and an offset such as `+05:30`, `-0800` or `+05`, are converted
//! to the native grammar in UTC. A date more than one day after the clock is refused
//! unless the command gives `--allow-future`.
//!
//! The storage never sees `now`. Each date that reaches a D card is a native date, so
//! a rebuild reads one fixed date, as the branch and tag amendment requires.
use crate::native_date::NativeDate;

/// The most nanoseconds that a date may be after the clock without `--allow-future`.
const ONE_DAY: i128 = 86_400 * 1_000_000_000;

/// The forms that `--date-override` takes, for its refusal.
const FORMS: &str = "give now, or YYYY-MM-DDTHH:MM:SS with up to nine digits of a second after a dot, in UTC or with an offset such as +05:30; or leave --date-override out to use the clock";

/// Read the clock as nanoseconds since the Unix epoch.
/// # Returns
/// The clock, or 0 when it reads before 1970, which no supported host does.
pub(crate) fn clock() -> i128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i128::try_from(elapsed.as_nanos()).unwrap_or(i128::MAX)
        })
}

/// Give the native date of an instant, with the given number of digits of a second.
/// # Arguments
/// * `nanos` - Nanoseconds since the Unix epoch.
/// * `digits` - The digits of a second, 0 through 9.
/// # Returns
/// The date, such as `2026-12-01T09:00:00.000`.
/// # Errors
/// Refuses an instant outside years 0001 through 9999.
fn format(nanos: i128, digits: usize) -> Result<String, String> {
    let date = NativeDate::from_epoch_nanos(nanos)
        .map_err(|_| "the date is outside the years 0001 through 9999".to_owned())?;
    // The display gives nine digits; keep the leading ones.
    let full = date.to_string();
    Ok(if digits == 0 {
        full[..19].to_owned()
    } else {
        full[..20 + digits].to_owned()
    })
}

/// Read an offset from UTC, such as `+05:30`, `-0800` or `+05`.
/// # Arguments
/// * `text` - The offset, with its sign.
/// # Returns
/// The offset in seconds east of UTC, or `None` for any other text.
fn offset(text: &str) -> Option<i64> {
    let (sign, rest) = match text.as_bytes().first()? {
        b'+' => (1, &text[1..]),
        b'-' => (-1, &text[1..]),
        _ => return None,
    };
    let digits: String = match rest.len() {
        2 | 4 => rest.to_owned(),
        5 if rest.as_bytes()[2] == b':' => format!("{}{}", &rest[..2], &rest[3..]),
        _ => return None,
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hours: i64 = digits[..2].parse().ok()?;
    let minutes: i64 = if digits.len() == 4 {
        digits[2..].parse().ok()?
    } else {
        0
    };
    (hours <= 23 && minutes <= 59).then_some(sign * (hours * 3600 + minutes * 60))
}

/// Read a date with a space in place of the `T`, or with an offset, as a native date in UTC.
/// # Arguments
/// * `text` - The date as given.
/// # Returns
/// The native date and its instant, or `None` when the text has neither form.
fn converted(text: &str) -> Option<(String, i128)> {
    if text.len() < 19 || !text.is_ascii() {
        return None;
    }
    let (head, rest) = text.split_at(19);
    if !matches!(head.as_bytes()[10], b'T' | b' ') {
        return None;
    }
    // The digits of a second, after a dot.
    let fraction = rest.strip_prefix('.').map_or(0, |after| {
        after.bytes().take_while(u8::is_ascii_digit).count()
    });
    if rest.starts_with('.') && !(1..=9).contains(&fraction) {
        return None;
    }
    let zone = &rest[if fraction == 0 { 0 } else { fraction + 1 }..];
    let shift = match zone {
        "" | "Z" => 0,
        zone => offset(zone)?,
    };
    let local = format!(
        "{}T{}{}",
        &head[..10],
        &head[11..],
        &rest[..rest.len() - zone.len()]
    );
    let nanos =
        NativeDate::parse(local.as_bytes()).ok()?.epoch_nanos() - i128::from(shift) * 1_000_000_000;
    Some((format(nanos, fraction).ok()?, nanos))
}

/// Give the native date of a command from its `--date-override`.
/// # Arguments
/// * `given` - The value of `--date-override`, or `None` when the command has none.
/// * `allow_future` - Whether `--allow-future` lets a date more than one day after the
///   clock pass.
/// * `now` - The clock, in nanoseconds since the Unix epoch.
/// # Returns
/// The native date for the D card.
/// # Errors
/// Refuses a date in no form that Gossil reads, and a date more than one day after the
/// clock without `allow_future`. Each refusal names the date and the way out.
pub(crate) fn resolve(
    given: Option<&str>,
    allow_future: bool,
    now: i128,
) -> Result<String, String> {
    let given = match given {
        None | Some("now") => return format(now - now.rem_euclid(1_000_000), 3),
        Some(given) => given,
    };
    let (date, nanos) = match NativeDate::parse(given.as_bytes()) {
        Ok(date) => (given.to_owned(), date.epoch_nanos()),
        Err(_) => converted(given).ok_or_else(|| {
            format!("the date {given:?} is not a date that Gossil reads: {FORMS}")
        })?,
    };
    if !allow_future && nanos > now.saturating_add(ONE_DAY) {
        return Err(format!(
            "the date {given:?} is more than one day after the clock, which reads {} UTC; check the date, or give --allow-future to record it",
            format(now - now.rem_euclid(1_000_000), 3)?
        ));
    }
    Ok(date)
}

/// The Julian day of the Unix epoch, in milliseconds, as SQLite counts them.
const EPOCH_JULIAN_MILLIS: i128 = 210_866_760_000_000;

/// Give the date of a command that takes its date from the clock, in its write
/// transaction.
///
/// The date is the clock, or one millisecond after the newest date that the new one must
/// follow when the clock does not pass that date. SQLite and Fossil keep a date to the
/// millisecond, in the D card and in the Julian day of `event.mtime`, so one millisecond
/// is the smallest step that keeps two dates apart. When SQLite rounded the newest
/// date down, it lost less than half a millisecond, so the new date still follows the
/// text of that date.
/// # Arguments
/// * `now` - The clock, in nanoseconds since the Unix epoch.
/// * `newest` - The Julian day of the newest date, or 0 when there is none.
/// * `allow_future` - Whether the date may be more than one day after the clock.
/// # Returns
/// The native date, to the millisecond, such as `2026-12-01T09:00:00.001`.
/// # Errors
/// Refuses a newest date that is more than one day after the clock, without
/// `allow_future`, because each later command would then take a date in the future
/// too. The refusal names the newest date, the clock and the way out.
pub(crate) fn after_newest(now: i128, newest: f64, allow_future: bool) -> Result<String, String> {
    let clock = now - now.rem_euclid(1_000_000);
    // A Julian day of the years 0001 through 9999 fits an i128 of milliseconds.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "the Julian day of a stored date is below 5.4 million days"
    )]
    let floor = (newest > 0.0 && newest.is_finite())
        .then(|| ((newest * 86_400_000.0).round() as i128 - EPOCH_JULIAN_MILLIS + 1) * 1_000_000);
    let date = floor.map_or(clock, |floor| floor.max(clock));
    if !allow_future && date > now.saturating_add(ONE_DAY) {
        let newest = format(date - 1_000_000, 3)?;
        return Err(format!(
            "the newest date of the repository, {newest} UTC, is more than one day after the clock, which reads {} UTC; check the clock, or give --allow-future to date this command one millisecond after the newest date",
            format(clock, 3)?
        ));
    }
    format(date, 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clock of the tests: 2026-12-07T10:00:00.123456789 UTC.
    const NOW: i128 = 1_796_637_600_123_456_789;

    /// No date and `now` give the clock to the millisecond, and a native date passes unchanged.
    #[test]
    fn the_clock_and_native_dates() {
        assert_eq!(
            resolve(None, false, NOW).unwrap(),
            "2026-12-07T10:00:00.123"
        );
        assert_eq!(
            resolve(Some("now"), false, NOW).unwrap(),
            "2026-12-07T10:00:00.123"
        );
        for given in [
            "2026-12-01T09:00:00",
            "2026-12-01T09:00:00.5",
            "2026-12-01T09:00:00Z",
        ] {
            assert_eq!(resolve(Some(given), false, NOW).unwrap(), given);
        }
    }

    /// An offset with a letter is not an offset, and an instant past the year 9999 is
    /// not a date.
    #[test]
    fn bad_offsets_and_far_instants() {
        assert_eq!(offset("+0a:00"), None);
        assert_eq!(offset("+05:30"), Some(19_800));
        let far = format(i128::from(i64::MAX) * 1_000_000_000, 3).unwrap_err();
        assert!(far.contains("outside the years 0001 through 9999"), "{far}");
    }

    /// A space and an offset become a native date in UTC, with the digits given.
    #[test]
    fn offsets_become_utc() {
        for (given, want) in [
            ("2026-12-07 23:00:00", "2026-12-07T23:00:00"),
            ("2026-12-08T11:00:00+05:00", "2026-12-08T06:00:00"),
            ("2026-12-07T20:00:00.250-0800", "2026-12-08T04:00:00.250"),
            ("2026-12-07T05:30:00+05:30", "2026-12-07T00:00:00"),
            ("2026-12-07T05:00:00+05", "2026-12-07T00:00:00"),
            ("2026-12-07 01:00:00Z", "2026-12-07T01:00:00"),
            ("2026-01-01T00:30:00+01:00", "2025-12-31T23:30:00"),
        ] {
            assert_eq!(resolve(Some(given), false, NOW).unwrap(), want, "{given}");
        }
    }

    /// Other forms are refused, and the refusal names the date and the forms.
    #[test]
    fn other_forms_are_refused() {
        for given in [
            "2026-12-08",
            "yesterday",
            "2026-12-08T11:00:00+5",
            "2026-12-08T11:00:00+24:00",
            "2026-12-08T11:00:00.",
            "2026-12-08T11:00:00.1234567890",
            "2026-12-08X11:00:00",
            "2026-12-08T11:00:00 +05:00",
        ] {
            let error = resolve(Some(given), false, NOW).unwrap_err();
            assert!(error.contains(&format!("{given:?}")), "{error}");
            assert!(error.contains("leave --date-override out"), "{error}");
        }
    }

    /// A date more than one day after the clock needs `--allow-future`.
    #[test]
    fn a_future_date_needs_the_flag() {
        let near = "2026-12-08T09:59:59";
        assert_eq!(resolve(Some(near), false, NOW).unwrap(), near);
        let far = "2026-12-08T10:00:01";
        let error = resolve(Some(far), false, NOW).unwrap_err();
        assert!(error.contains("--allow-future"), "{error}");
        assert!(error.contains("2026-12-07T10:00:00.123 UTC"), "{error}");
        assert_eq!(resolve(Some(far), true, NOW).unwrap(), far);
        // An offset counts too: 11:00 at -12:00 is 23:00 UTC of the next day.
        assert!(resolve(Some("2026-12-08T11:00:00-12:00"), false, NOW).is_err());
    }

    /// The Julian day of a date, as SQLite's `julianday` gives it, in whole
    /// milliseconds, rounded.
    fn julian(nanos: i128) -> f64 {
        let millis = (nanos + 500_000).div_euclid(1_000_000) + EPOCH_JULIAN_MILLIS;
        millis as f64 / 86_400_000.0
    }

    /// The clock wins when it passes the newest date; otherwise the date is one
    /// millisecond after it, and a run of such dates keeps a strict order.
    #[test]
    fn the_clock_or_one_millisecond_after_the_newest() {
        assert_eq!(
            after_newest(NOW, 0.0, false).unwrap(),
            "2026-12-07T10:00:00.123"
        );
        let earlier = julian(NOW - 5_000_000_000);
        assert_eq!(
            after_newest(NOW, earlier, false).unwrap(),
            "2026-12-07T10:00:00.123"
        );
        let same = julian(NOW);
        assert_eq!(
            after_newest(NOW, same, false).unwrap(),
            "2026-12-07T10:00:00.124"
        );
        // A newest date with more digits, which SQLite rounds up or down.
        for (given, want) in [
            ("2026-12-07T10:00:05.1234", "2026-12-07T10:00:05.124"),
            ("2026-12-07T10:00:05.1236", "2026-12-07T10:00:05.125"),
            ("2026-12-07T10:00:05.9996", "2026-12-07T10:00:06.001"),
        ] {
            let nanos = NativeDate::parse(given.as_bytes()).unwrap().epoch_nanos();
            let next = after_newest(NOW, julian(nanos), false).unwrap();
            assert_eq!(next, want, "{given}");
            assert!(next.as_str() > given, "{given}");
        }
        // A thousand dates chained one after the other each follow the last.
        let mut newest = julian(NOW + 60_000_000_000);
        let mut last = String::new();
        for _ in 0..1000 {
            let next = after_newest(NOW, newest, false).unwrap();
            assert!(next > last, "{next} after {last}");
            let nanos = NativeDate::parse(next.as_bytes()).unwrap().epoch_nanos();
            let julian = julian(nanos);
            assert!(julian > newest, "{next}");
            newest = julian;
            last = next;
        }
    }

    /// A newest date more than one day after the clock needs `--allow-future`, and the
    /// refusal names that date and the clock.
    #[test]
    fn a_newest_date_far_ahead_needs_the_flag() {
        let ahead = julian(NOW + ONE_DAY - 1_000_000);
        assert_eq!(
            after_newest(NOW, ahead, false).unwrap(),
            "2026-12-08T10:00:00.123"
        );
        let far = julian(NOW + ONE_DAY);
        let error = after_newest(NOW, far, false).unwrap_err();
        assert!(error.contains("2026-12-08T10:00:00.123 UTC"), "{error}");
        assert!(error.contains("2026-12-07T10:00:00.123 UTC"), "{error}");
        assert!(error.contains("--allow-future"), "{error}");
        assert_eq!(
            after_newest(NOW, far, true).unwrap(),
            "2026-12-08T10:00:00.124"
        );
    }
}
