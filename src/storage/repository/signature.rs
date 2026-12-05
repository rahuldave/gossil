//! Decide from its size and modification time whether a tracked file needs a read.
//!
//! The rule comes from `vfile_check_signature` in Fossil's `src/vfile.c`, with the
//! guard of Git for a racy file added. A file whose size differs from its recorded
//! version has changed. A file whose size and whole-second modification time equal
//! the checkout record is unchanged, and neither commit nor status reads it. Any other
//! file is read and hashed.
//!
//! The guard is for a racy file, whose recorded time is not at least two seconds before
//! the racy stamp. Each status and commit reads and hashes such a file again. The racy
//! stamp is the second at which the last commit or update that wrote the checkout
//! records began.
//! An edit of the same size in the same second as that commit keeps the time and the
//! size, so only its bytes can show it.
//!
//! ## Recommendations
//! Keep `--hash` as the full check, and keep the guard for every command that skips files.

/// The Julian day of the Unix epoch, as SQLite counts days.
const UNIX_EPOCH_JULIAN_DAY: f64 = 2_440_587.5;

/// One Julian day holds this many seconds.
const SECONDS_PER_DAY: f64 = 86_400.0;

/// Give the whole Unix second of a native Julian day, such as the time of a receipt.
/// # Arguments
/// * `julian` - The `rcvfrom.mtime` of the receipt of the commit that recorded the files.
/// # Returns
/// The second, rounded down, or `None` when the day is not finite or the second does
/// not fit. With `None`, no file is trusted and every file is read.
pub(super) fn receipt_second(julian: f64) -> Option<i64> {
    let seconds = ((julian - UNIX_EPOCH_JULIAN_DAY) * SECONDS_PER_DAY).floor();
    // Within the bounds of i64 as f64. NaN and the infinities are outside them.
    (-9.2e18..=9.2e18)
        .contains(&seconds)
        .then_some(seconds as i64)
}

/// Say whether a file is unchanged by its size and time, without reading it.
///
/// The file is unchanged when its size and its modification time in whole seconds
/// equal the record, and the recorded time is at least two seconds before the racy
/// stamp. The clock of a file system can run
/// up to one tick behind the system clock, so the rule keeps one second of margin. A
/// write that follows the commit gets a time no earlier than one second before its
/// second.
/// # Arguments
/// * `recorded_size` - The size of the recorded version, `blob.size` of its row.
/// * `recorded_mtime` - The time in the checkout record, `g_vfile.mtime`.
/// * `stamp` - The racy stamp, which is the second at which the commit that wrote the
///   record began, or `None` when it is unknown.
/// * `size` - The size of the file now.
/// * `mtime` - The modification time of the file now, in whole seconds.
/// # Returns
/// `true` when the file need not be read.
pub(super) fn unchanged(
    recorded_size: i64,
    recorded_mtime: i64,
    stamp: Option<i64>,
    size: u64,
    mtime: i64,
) -> bool {
    u64::try_from(recorded_size).is_ok_and(|recorded| recorded == size)
        && recorded_mtime == mtime
        && stamp.is_some_and(|second| recorded_mtime.checked_add(2).is_some_and(|m| m <= second))
}

#[cfg(test)]
mod tests {
    //! Check the rule of size and time and its guard at each boundary.
    use super::*;

    /// The Unix epoch is Julian day 2440587.5, and a day later is 86,400 seconds.
    #[test]
    fn receipt_second_counts_from_the_unix_epoch() {
        assert_eq!(receipt_second(2_440_587.5), Some(0));
        assert_eq!(receipt_second(2_440_588.5), Some(86_400));
        // Half a second past the epoch rounds down, and half a second before it too.
        assert_eq!(receipt_second(2_440_587.5 + 0.5 / 86_400.0), Some(0));
        assert_eq!(receipt_second(2_440_587.5 - 0.5 / 86_400.0), Some(-1));
        assert_eq!(receipt_second(f64::NAN), None);
        assert_eq!(receipt_second(f64::INFINITY), None);
        assert_eq!(receipt_second(1e300), None);
    }

    /// Size first, then time, then the guard, as in Fossil and Git.
    #[test]
    fn a_file_is_trusted_only_by_equal_size_and_time_before_the_guard() {
        // Equal size and time, two seconds before the commit: not read.
        assert!(unchanged(1024, 100, Some(102), 1024, 100));
        // Another size: read, whatever the time.
        assert!(!unchanged(1024, 100, Some(200), 1023, 100));
        // Another time alone: read and hashed.
        assert!(!unchanged(1024, 100, Some(200), 1024, 101));
        // The racy file: the recorded time is the second of the commit, or one second
        // before it, or later. It is read again.
        assert!(!unchanged(1024, 100, Some(100), 1024, 100));
        assert!(!unchanged(1024, 101, Some(102), 1024, 101));
        assert!(!unchanged(1024, 105, Some(100), 1024, 105));
        // No commit second: nothing is trusted.
        assert!(!unchanged(1024, 100, None, 1024, 100));
        // A negative recorded size never matches, and the guard does not overflow.
        assert!(!unchanged(-1, 100, Some(200), u64::MAX, 100));
        assert!(!unchanged(1024, i64::MAX, Some(i64::MAX), 1024, i64::MAX));
    }
}
