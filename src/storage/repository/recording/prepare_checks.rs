//! Check that a commit prepared before its write transaction stores what a commit
//! that reads its files in the transaction stores, byte for byte, and that a file
//! changed after the preparation makes the commit read it again.
use super::edit_checks::{Work, bounds};
use super::*;
use std::time::Duration;

/// The stored files, their deltas and the count of check-ins stored as deltas.
type Stored = (Vec<Vec<Value>>, Vec<Vec<Value>>, Vec<Vec<Value>>);

/// Read the stored files and their deltas, and the count of check-ins stored as deltas.
///
/// Each history names its private line at random, so the check-ins of two histories
/// differ, and only their count is compared.
/// # Arguments
/// * `owner` - The open repository.
/// # Returns
/// Each file as its name, size and stored bytes, and each delta of a file as the names
/// of the file and of its source, in order, with the count of the check-ins stored as
/// deltas.
async fn stored(owner: &mut LocalOwnerRepository) -> Stored {
    let mut tx = owner.store.begin_write().await.unwrap();
    let blobs = tx
        .query("SELECT uuid,size,content FROM blob WHERE rid NOT IN (SELECT objid FROM event) ORDER BY uuid")
        .await
        .unwrap();
    let deltas = tx
        .query(
            "SELECT (SELECT uuid FROM blob WHERE rid=d.rid),(SELECT uuid FROM blob WHERE rid=d.srcid) FROM delta d WHERE rid NOT IN (SELECT objid FROM event) ORDER BY 1",
        )
        .await
        .unwrap();
    let checkins = tx
        .query("SELECT count(*) FROM delta WHERE rid IN (SELECT objid FROM event)")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    (blobs, deltas, checkins)
}

/// Run one history: large files, then an edit of each, then a file set to the bytes
/// of another, so that the commit meets a name that the repository holds.
/// # Arguments
/// * `prepare` - Whether the commits prepare their files.
/// # Returns
/// The stored artifacts and deltas, and the paths that the commits took from their
/// preparation.
async fn history(prepare: bool) -> (Stored, Vec<String>) {
    let _unprepared = (!prepare).then(Unprepared::new);
    let mut w = Work::new().await;
    RECORDING_PREPARED.with(|slot| slot.borrow_mut().clear());
    let text = |name: &str, round: usize| {
        (0..200)
            .map(|line| {
                format!(
                    "{name} line {line} of round {}\n",
                    if line == 77 { round } else { 0 }
                )
            })
            .collect::<String>()
    };
    for round in 1..=2 {
        for name in ["a", "b", "c"] {
            std::fs::write(w.root.join(name), text(name, round)).unwrap();
        }
        assert!(w.commit(false).await.0);
    }
    // "a" takes the bytes of "b", which the repository holds.
    std::fs::write(w.root.join("a"), text("b", 2)).unwrap();
    assert!(w.commit(false).await.0);
    let used = RECORDING_PREPARED.with(|slot| slot.take());
    (stored(&mut w.owner).await, used)
}

/// A prepared history stores the same artifacts and the same deltas as one that reads
/// each file in the transaction. The prepared history took every file from the
/// preparation, except "a" with the bytes of "b". It took the bytes of each file that
/// the preparation read, and the facts of each file that it skipped. The repository holds those bytes, so the transaction reads
/// that file again and compares it with the stored version.
#[tokio::test]
async fn a_prepared_commit_stores_the_same_bytes() {
    let (unprepared, none) = history(false).await;
    assert!(none.is_empty());
    let (prepared, used) = history(true).await;
    assert_eq!(used, ["a", "b", "c", "a", "b", "c", "b", "c"]);
    assert!(
        !prepared.1.is_empty(),
        "the history stores no delta of a file"
    );
    assert_ne!(
        prepared.2,
        [[Value::Integer(0)]],
        "the history stores no delta of a check-in"
    );
    assert_eq!(prepared, unprepared);
}

/// A file changed after the preparation and before the write transaction is read
/// again. The commit rolls back at its final recheck, runs once more without the
/// preparation, and records the new bytes.
#[tokio::test]
async fn a_file_changed_after_the_preparation_is_read_again() {
    let mut w = Work::new().await;
    std::fs::write(w.root.join("a"), b"first edit").unwrap();
    let path = w.root.join("a");
    AFTER_PREPARE.with(|slot| {
        slot.set(Some(Box::new(move || {
            std::fs::write(&path, b"second edit, after the preparation").unwrap();
        })))
    });
    RECORDING_PREPARED.with(|slot| slot.borrow_mut().clear());
    let (recorded, read) = w.commit(false).await;
    assert!(recorded);
    // The first run took each file from the preparation, and the second read "a"
    // again.
    assert_eq!(RECORDING_PREPARED.with(|slot| slot.take()), ["a", "b", "c"]);
    assert_eq!(read, ["a", "a"]);
    let (blobs, _, _) = stored(&mut w.owner).await;
    let mut work = Budget::new(bounds().content).unwrap();
    let first = native_name(b"first edit", &mut work).unwrap();
    let second = native_name(b"second edit, after the preparation", &mut work).unwrap();
    let names: Vec<_> = blobs.iter().map(|row| row[0].clone()).collect();
    assert!(names.contains(&Value::Text(second)));
    assert!(!names.contains(&Value::Text(first)));
    // The next commit finds nothing to record.
    std::thread::sleep(Duration::from_millis(10));
    assert!(!w.commit(false).await.0);
}

/// A file that the preparation trusted, and that is edited while the commit waits for
/// the write lock, is not lost to a commit with no change. The recheck of the commit
/// with no change sees the edit, and the commit runs once more and records it.
#[tokio::test]
async fn an_edit_while_the_commit_waits_is_recorded() {
    let mut w = Work::new().await;
    let path = w.root.join("a");
    AFTER_PREPARE.with(|slot| {
        slot.set(Some(Box::new(move || {
            std::fs::write(&path, b"edited while the commit waited").unwrap();
        })))
    });
    let (recorded, read) = w.commit(false).await;
    assert!(recorded);
    assert_eq!(read, ["a"]);
    let (blobs, _, _) = stored(&mut w.owner).await;
    let mut work = Budget::new(bounds().content).unwrap();
    let edited = native_name(b"edited while the commit waited", &mut work).unwrap();
    assert!(
        blobs
            .iter()
            .any(|row| row[0] == Value::Text(edited.clone()))
    );
}

/// A file removed while the commit waits for the write lock is named beside a file
/// that was already missing.
#[tokio::test]
async fn a_file_removed_while_the_commit_waits_is_named() {
    let mut w = Work::new().await;
    std::fs::remove_file(w.root.join("b")).unwrap();
    let path = w.root.join("a");
    AFTER_PREPARE
        .with(|slot| slot.set(Some(Box::new(move || std::fs::remove_file(&path).unwrap()))));
    let (outcome, _) = w.try_commit(false).await;
    assert_eq!(
        outcome.unwrap_err().operation,
        "the tracked files \"a\", \"b\" are missing from the checkout; restore them, or run gos v rm to stop tracking them"
    );
}

/// The spool gives back the bytes that it holds, and refuses bytes that changed on the
/// disk and a region past its end.
#[test]
fn the_spool_refuses_changed_and_missing_bytes() {
    use super::prepare::{Region, Spool};
    use std::os::unix::fs::FileExt;
    let temp = tempfile::tempdir().unwrap();
    let mut spool = Spool::create(temp.path()).unwrap();
    // The spool has no name in the folder.
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    let first = spool.put(b"first envelope").unwrap();
    let second = spool.put(b"second envelope").unwrap();
    assert_eq!(spool.get(&first).unwrap(), b"first envelope");
    assert_eq!(spool.get(&second).unwrap(), b"second envelope");
    spool.file.write_all_at(b"F", first.offset).unwrap();
    assert_eq!(
        spool.get(&first).unwrap_err().operation,
        "the spool of the commit changed on the disk; nothing was stored; run the command again"
    );
    let past = Region {
        offset: 1000,
        len: 4,
        crc: 0,
    };
    assert_eq!(spool.get(&past).unwrap_err().operation, "commit spool");
}
