//! Decide from its size, modification time, inode and change time whether a tracked
//! file needs a read.
//!
//! The rule comes from `vfile_check_signature` in Fossil's `src/vfile.c`. Gossil adds
//! two guards of Git, the guard for a racy file, and the inode and change time of
//! `ie_match_stat` in Git's `read-cache.c`. A file whose size differs from its recorded
//! version has changed. A file whose size, whole-second modification time, inode and
//! change time equal the checkout record is unchanged, and neither commit nor status
//! reads it. Any other file is read and hashed.
//!
//! Fossil compares the size and the modification time alone, so a file of the same size
//! that `mv` puts in place with the same modification time looks unchanged until
//! `--hash`. Git also compares the inode and the change time, in seconds and
//! nanoseconds. A rename into place gives the path another inode. Every write,
//! `chmod` and rename sets the change time to the clock, which a program cannot set back
//! without setting the system clock back. So Gossil records both in `g_vfile` and
//! `g_undo_vfile`, as Git does in its index.
//!
//! When a record has no inode or no change time, the file is always read.
//! `forget_racy_times` sets the time of a record to 0 instead, so the next command
//! reads that file too.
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
//! Every command that writes `g_vfile.mtime` from a file writes its inode and change time
//! too, through `Identity::values`.

use libsql::Value;

/// The inode and the change time of a file, which a rename into place changes.
///
/// Gossil builds only for Unix systems, whose `stat` gives both. The change time is in
/// nanoseconds since the Unix epoch, as `st_ctime` and `st_ctime_nsec` give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    /// The inode number, as the bits of a signed integer, since SQLite stores `i64`.
    pub(super) inode: i64,
    /// The change time in nanoseconds since the Unix epoch.
    pub(super) ctime: i64,
}

impl Identity {
    /// Make the identity of a file from the facts of its `stat`.
    /// # Arguments
    /// * `inode` - The inode number.
    /// * `seconds` - The whole seconds of the change time.
    /// * `nanos` - The nanoseconds of the change time.
    /// # Returns
    /// The identity, or `None` when the change time does not fit 64 bits of
    /// nanoseconds. A file with no identity is always read.
    pub(super) fn from_stat(inode: u64, seconds: i64, nanos: i64) -> Option<Self> {
        let ctime = seconds.checked_mul(1_000_000_000)?.checked_add(nanos)?;
        Some(Self {
            // The bits of the inode, kept whole: two inodes differ as integers.
            inode: inode as i64,
            ctime,
        })
    }

    /// Give the two values that a row stores, `inode` and `ctime`.
    /// # Arguments
    /// * `identity` - The identity, or `None` for a file that the next check reads.
    /// # Returns
    /// Two integers, or two NULLs.
    pub(super) fn values(identity: Option<Self>) -> [Value; 2] {
        match identity {
            Some(Self { inode, ctime }) => [Value::Integer(inode), Value::Integer(ctime)],
            None => [Value::Null, Value::Null],
        }
    }

    /// Read the identity that a row stores.
    /// # Arguments
    /// * `inode` - The stored `inode`.
    /// * `ctime` - The stored `ctime`.
    /// # Returns
    /// The identity when both are integers, and `None` when either is NULL.
    /// # Errors
    /// Refuses another type, or one integer and one NULL.
    pub(super) fn read(inode: &Value, ctime: &Value) -> Result<Option<Self>, super::StorageError> {
        match (inode, ctime) {
            (Value::Integer(inode), Value::Integer(ctime)) => Ok(Some(Self {
                inode: *inode,
                ctime: *ctime,
            })),
            (Value::Null, Value::Null) => Ok(None),
            _ => Err(super::StorageError::state("tracked file identity shape")),
        }
    }
}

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

/// The facts of a file now that the rule compares with its record.
#[derive(Clone, Copy, Debug)]
pub(super) struct Signature {
    /// The size in bytes.
    pub(super) size: u64,
    /// The modification time in whole seconds.
    pub(super) mtime: i64,
    /// The inode and the change time.
    pub(super) identity: Option<Identity>,
}

/// Say whether a file is unchanged by its size, time, inode and change time, without
/// reading it.
///
/// The file is unchanged when its size, its modification time in whole seconds, its
/// inode and its change time equal the record, and the recorded time is at least two
/// seconds before the racy stamp. The clock of a file system can run
/// up to one tick behind the system clock, so the rule keeps one second of margin. A
/// write that follows the commit gets a time no earlier than one second before its
/// second.
/// # Arguments
/// * `recorded_size` - The size of the recorded version, `blob.size` of its row.
/// * `recorded_mtime` - The time in the checkout record, `g_vfile.mtime`.
/// * `recorded` - The inode and change time in the checkout record, or `None`.
/// * `stamp` - The racy stamp, which is the second at which the commit that wrote the
///   record began, or `None` when it is unknown.
/// * `now` - The facts of the file now.
/// # Returns
/// `true` when the file need not be read.
pub(super) fn unchanged(
    recorded_size: i64,
    recorded_mtime: i64,
    recorded: Option<Identity>,
    stamp: Option<i64>,
    now: Signature,
) -> bool {
    u64::try_from(recorded_size).is_ok_and(|size| size == now.size)
        && recorded_mtime == now.mtime
        && recorded.is_some()
        && recorded == now.identity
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

    /// The identity of the tests.
    const ID: Option<Identity> = Some(Identity {
        inode: 7,
        ctime: 99,
    });

    /// A record or a file with the identity [`ID`].
    fn sig(size: u64, mtime: i64) -> Signature {
        Signature {
            size,
            mtime,
            identity: ID,
        }
    }

    /// Size first, then time, then the guard, as in Fossil and Git.
    #[test]
    fn a_file_is_trusted_only_by_equal_size_and_time_before_the_guard() {
        // Equal size and time, two seconds before the commit: not read.
        assert!(unchanged(1024, 100, ID, Some(102), sig(1024, 100)));
        // Another size: read, whatever the time.
        assert!(!unchanged(1024, 100, ID, Some(200), sig(1023, 100)));
        // Another time alone: read and hashed.
        assert!(!unchanged(1024, 100, ID, Some(200), sig(1024, 101)));
        // The racy file: the recorded time is the second of the commit, or one second
        // before it, or later. It is read again.
        assert!(!unchanged(1024, 100, ID, Some(100), sig(1024, 100)));
        assert!(!unchanged(1024, 101, ID, Some(102), sig(1024, 101)));
        assert!(!unchanged(1024, 105, ID, Some(100), sig(1024, 105)));
        // No commit second: nothing is trusted.
        assert!(!unchanged(1024, 100, ID, None, sig(1024, 100)));
        // A negative recorded size never matches, and the guard does not overflow.
        assert!(!unchanged(-1, 100, ID, Some(200), sig(u64::MAX, 100)));
        assert!(!unchanged(
            1024,
            i64::MAX,
            ID,
            Some(i64::MAX),
            sig(1024, i64::MAX)
        ));
    }

    /// A rename into place keeps the size and the time, and changes the inode or the
    /// change time, so the file is read. A file whose record has no identity is read.
    #[test]
    fn another_inode_or_change_time_or_no_identity_is_read() {
        let other_inode = Signature {
            identity: Some(Identity {
                inode: 8,
                ctime: 99,
            }),
            ..sig(1024, 100)
        };
        let other_ctime = Signature {
            identity: Some(Identity {
                inode: 7,
                ctime: 100,
            }),
            ..sig(1024, 100)
        };
        let none = Signature {
            identity: None,
            ..sig(1024, 100)
        };
        assert!(!unchanged(1024, 100, ID, Some(200), other_inode));
        assert!(!unchanged(1024, 100, ID, Some(200), other_ctime));
        assert!(!unchanged(1024, 100, None, Some(200), none));
        assert!(!unchanged(1024, 100, None, Some(200), sig(1024, 100)));
        assert!(!unchanged(1024, 100, ID, Some(200), none));
    }

    /// The change time counts nanoseconds, the inode keeps its bits, and the stored
    /// values read back. A change time that does not fit gives no identity.
    #[test]
    fn identities_convert_store_and_read_exactly() {
        assert_eq!(
            Identity::from_stat(u64::MAX, 2, 5),
            Some(Identity {
                inode: -1,
                ctime: 2_000_000_005
            })
        );
        assert_eq!(Identity::from_stat(1, i64::MAX, 0), None);
        assert_eq!(
            Identity::from_stat(1, i64::MAX / 1_000_000_000, i64::MAX),
            None
        );
        let id = Identity { inode: 3, ctime: 4 };
        let [inode, ctime] = Identity::values(Some(id));
        assert_eq!(Identity::read(&inode, &ctime).unwrap(), Some(id));
        let [inode, ctime] = Identity::values(None);
        assert_eq!(Identity::read(&inode, &ctime).unwrap(), None);
        for (inode, ctime) in [
            (Value::Integer(1), Value::Null),
            (Value::Null, Value::Integer(1)),
            (Value::Text("1".into()), Value::Integer(1)),
        ] {
            assert_eq!(
                Identity::read(&inode, &ctime).unwrap_err().operation,
                "tracked file identity shape"
            );
        }
    }
}
