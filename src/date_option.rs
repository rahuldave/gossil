//! Read the `--date-override` of a command that writes a check-in or a control artifact.
//!
//! A command may leave the option out. Without it, or with `now`, the date is the time
//! of the clock in UTC, to the millisecond. A date in the native grammar, `YYYY-MM-DDTHH:MM:SS[.fraction][Z]`,
//! passes unchanged. A space in place of the `T`, and an offset such as `+05:30`,
//! `-0800` or `+05`, are converted to the native grammar in UTC. A date more than one
//! day after the clock is refused unless the command gives `--allow-future`.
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
}
