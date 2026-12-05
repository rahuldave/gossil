//! Behavior tests of the writer of deltas, rule by rule of `content_deltify` in Fossil.
//!
//! Each fixture is a repository of the newest catalog with a few full artifacts at
//! fixed RIDs. Each case calls [`WriteTransaction::deltify`] for one pair, and checks
//! what it stored, what it left as it was, and that each changed artifact reads back.
use super::*;
use crate::{
    artifact::ParseLimits,
    content_hash,
    storage::{InitializeOptions, LocalOwnerRepository, LocalStore, content::Limits},
};
use std::path::{Path, PathBuf};

/// Repository identity of every fixture.
const REPOSITORY: &str = "0123456789abcdef0123456789abcdef01234567";
/// The RID of the old version in each fixture.
const OLD: i64 = 1000;
/// The RID of the new version in each fixture.
const NEW: i64 = 1001;

/// Content limits that bound one artifact, with generous totals.
fn limits() -> Limits {
    Limits {
        max_stored_bytes: 1 << 20,
        max_output_bytes: 1 << 20,
        max_total_stored_bytes: 1 << 40,
        max_total_decoded_bytes: 1 << 40,
    }
}

/// SHA3-256 native name of `bytes`.
fn hash(bytes: &[u8]) -> String {
    content_hash::hex(&content_hash::sha3(bytes, 256).unwrap())
}

/// Text of `lines` numbered lines, with one extra line after line `extra`, if any.
fn text(lines: usize, extra: Option<usize>) -> Vec<u8> {
    let mut text = String::new();
    for line in 0..lines {
        text.push_str(&format!("line {line} of the tracked text\n"));
        if extra == Some(line) {
            text.push_str("one added line\n");
        }
    }
    text.into_bytes()
}

/// Bytes with no repeated run that a delta could copy, from a simple generator.
fn noise(seed: u64, length: usize) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u8
        })
        .collect()
}

/// Make an empty repository of the newest catalog.
/// # Arguments
/// * `dir` - An empty folder.
/// # Returns
/// The repository file.
async fn repository(dir: &Path) -> PathBuf {
    let path = dir.join("repository");
    let options = InitializeOptions {
        repository_id: REPOSITORY,
        owner_id: "owner",
        date: "2026-11-18 12:34:56.125",
        user: b"Local Owner",
        password: "secret",
        sha1: false,
        content_limits: limits(),
        parse_limits: ParseLimits {
            input_bytes: 4096,
            cards: 4096,
            owned_bytes: 1 << 20,
            entries: 64,
        },
    };
    drop(
        LocalOwnerRepository::initialize(&path, options)
            .await
            .unwrap(),
    );
    path
}

/// Store one full artifact at a fixed RID.
/// # Arguments
/// * `tx` - The open transaction.
/// * `rid` - The RID.
/// * `bytes` - The content.
/// * `private` - True to mark it private.
async fn put(tx: &mut WriteTransaction<'_>, rid: i64, bytes: &[u8], private: bool) {
    tx.execute_bound(
        "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(?1,1,?2,?3,?4)",
        vec![
            Value::Integer(rid),
            Value::Integer(bytes.len() as i64),
            Value::Text(hash(bytes)),
            Value::Blob(compression::pack(bytes, -1).unwrap()),
        ],
    )
    .await
    .unwrap();
    if private {
        tx.execute_bound(
            "INSERT INTO private(rid) VALUES(?1)",
            vec![Value::Integer(rid)],
        )
        .await
        .unwrap();
    }
}

/// Store `rid` as a delta of `source` with plain SQL, as a fixture.
/// # Arguments
/// * `tx` - The open transaction.
/// * `rid` - The target, already stored in full.
/// * `source` - The source.
/// * `target` - The bytes of the target.
/// * `base` - The bytes of the source.
async fn as_delta(
    tx: &mut WriteTransaction<'_>,
    rid: i64,
    source: i64,
    target: &[u8],
    base: &[u8],
) {
    let delta = crate::delta::create(base, target).unwrap();
    tx.execute_bound(
        "UPDATE blob SET content=?1 WHERE rid=?2",
        vec![
            Value::Blob(compression::pack(&delta, -1).unwrap()),
            Value::Integer(rid),
        ],
    )
    .await
    .unwrap();
    tx.execute_bound(
        "INSERT INTO delta(rid,srcid) VALUES(?1,?2)",
        vec![Value::Integer(rid), Value::Integer(source)],
    )
    .await
    .unwrap();
}

/// The stored row of one RID: its envelope and its delta source.
/// # Arguments
/// * `tx` - The open transaction.
/// * `rid` - The RID.
/// # Returns
/// The envelope and the source, `None` for a full artifact.
async fn stored(tx: &mut WriteTransaction<'_>, rid: i64) -> (Vec<u8>, Option<i64>) {
    let rows = tx
        .query_bound(
            "SELECT b.content,d.srcid FROM blob b LEFT JOIN delta d ON d.rid=b.rid WHERE b.rid=?1",
            vec![Value::Integer(rid)],
        )
        .await
        .unwrap();
    let [row] = rows.as_slice() else {
        panic!("no row {rid}")
    };
    let Value::Blob(content) = &row[0] else {
        panic!("no content {rid}")
    };
    (content.clone(), row[1].as_integer().copied())
}

/// Read one RID through its chain with a fresh budget.
/// # Arguments
/// * `tx` - The open transaction.
/// * `rid` - The RID.
/// # Returns
/// Its verified bytes.
async fn read(tx: &mut WriteTransaction<'_>, rid: i64) -> Vec<u8> {
    let mut budget = Budget::new(limits()).unwrap();
    tx.read_rid(rid, &mut budget).await.unwrap()
}

#[tokio::test(flavor = "current_thread")]
/// Two versions of 200,000 bytes with one line added: the old one becomes a delta of
/// less than 100 stored bytes against the new one, byte for byte the delta of the
/// encoder, and it reads back. The new one stays full, and a second call finds the old
/// one already a delta.
async fn one_added_line_stores_the_old_version_as_a_small_delta() {
    let temp = tempfile::tempdir().unwrap();
    let path = repository(temp.path()).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let old = text(8_000, None)[..200_000].to_vec();
    let mut new = old.clone();
    new.splice(100_000..100_000, b"one added line\n".iter().copied());
    put(&mut tx, OLD, &old, true).await;
    put(&mut tx, NEW, &new, true).await;
    let mut budget = Budget::new(limits()).unwrap();
    let mut rewritten = BTreeSet::new();
    assert_eq!(
        tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::Made
    );
    assert_eq!(rewritten, BTreeSet::from([OLD]));
    let (envelope, source) = stored(&mut tx, OLD).await;
    assert_eq!(source, Some(NEW));
    assert!(envelope.len() < 100, "{}", envelope.len());
    let compression::Unpacked::Bytes(delta) = compression::unpack(&envelope, 1 << 20).unwrap()
    else {
        panic!("empty delta")
    };
    assert_eq!(delta, crate::delta::create(&new, &old).unwrap());
    assert_eq!(stored(&mut tx, NEW).await.1, None);
    tx.prove_rewritten(&rewritten, &mut budget).await.unwrap();
    assert_eq!(read(&mut tx, OLD).await, old);
    assert_eq!(
        tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::AlreadyDelta
    );
    tx.rollback().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
/// Each refusal of `content_deltify` leaves both artifacts as they were: a target or a
/// source under 50 bytes, the same artifact, a public target with a private source,
/// a delta of 75 percent or more, and a target that is missing, a phantom or shunned.
/// A public source under a private target, and a public pair, are allowed.
async fn each_refusal_of_fossil_leaves_both_artifacts_as_they_were() {
    let long = text(40, None);
    let long_new = text(40, Some(20));
    // Each case: its name, the target bytes and privacy, the source bytes and privacy,
    // and the answer.
    type Case = (&'static str, Vec<u8>, bool, Vec<u8>, bool, Deltified);
    let cases: Vec<Case> = vec![
        (
            "small target",
            b"x".repeat(49),
            true,
            long.clone(),
            true,
            Deltified::TooSmall,
        ),
        (
            "small source",
            long.clone(),
            true,
            b"x".repeat(49),
            true,
            Deltified::SmallSource,
        ),
        (
            "floor target",
            b"x".repeat(50),
            true,
            b"x".repeat(60),
            true,
            Deltified::Made,
        ),
        (
            "private source",
            long.clone(),
            false,
            long_new.clone(),
            true,
            Deltified::PrivateSource,
        ),
        (
            "public source",
            long.clone(),
            true,
            long_new.clone(),
            false,
            Deltified::Made,
        ),
        (
            "public pair",
            long.clone(),
            false,
            long_new.clone(),
            false,
            Deltified::Made,
        ),
        (
            "unrelated",
            noise(1, 4096),
            true,
            noise(2, 4096),
            true,
            Deltified::NotSmaller,
        ),
    ];
    for (case, old, old_private, new, new_private, expected) in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = repository(temp.path()).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        put(&mut tx, OLD, &old, old_private).await;
        put(&mut tx, NEW, &new, new_private).await;
        let before = (stored(&mut tx, OLD).await, stored(&mut tx, NEW).await);
        let mut budget = Budget::new(limits()).unwrap();
        let mut rewritten = BTreeSet::new();
        let outcome = tx
            .deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap();
        assert_eq!(outcome, expected, "{case}");
        if expected == Deltified::Made {
            assert_eq!(stored(&mut tx, OLD).await.1, Some(NEW), "{case}");
            tx.prove_rewritten(&rewritten, &mut budget).await.unwrap();
        } else {
            assert!(rewritten.is_empty(), "{case}");
            assert_eq!(
                (stored(&mut tx, OLD).await, stored(&mut tx, NEW).await),
                before,
                "{case}"
            );
            // A refusal after the loop walk can change in a later call.
            let late = matches!(outcome, Deltified::SmallSource | Deltified::NotSmaller);
            assert_eq!(outcome.repeats(), !late, "{case}");
        }
        assert_eq!(read(&mut tx, OLD).await, old, "{case}");
        tx.rollback().await.unwrap();
    }
    // The same artifact, and a target that is a phantom, missing or shunned.
    let temp = tempfile::tempdir().unwrap();
    let path = repository(temp.path()).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    put(&mut tx, OLD, &long, true).await;
    put(&mut tx, NEW, &long_new, true).await;
    let mut budget = Budget::new(limits()).unwrap();
    let mut rewritten = BTreeSet::new();
    assert_eq!(
        tx.deltify(OLD, OLD, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::SameArtifact
    );
    assert_eq!(
        tx.deltify(77_777, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::Unavailable
    );
    tx.execute_bound(
        "INSERT INTO shun(uuid) VALUES(?1)",
        vec![Value::Text(hash(&long))],
    )
    .await
    .unwrap();
    assert_eq!(
        tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::Unavailable
    );
    tx.execute_bound("DELETE FROM shun", vec![]).await.unwrap();
    tx.execute_bound(
        "UPDATE blob SET size=-1,content=NULL WHERE rid=?1",
        vec![Value::Integer(OLD)],
    )
    .await
    .unwrap();
    assert_eq!(
        tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::Unavailable
    );
    assert!(Deltified::Unavailable.repeats() && Deltified::SameArtifact.repeats());
    assert!(!Deltified::Loop.repeats() && !Deltified::AlreadyDelta.repeats());
    assert!(rewritten.is_empty());
    tx.rollback().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
/// The rule of 75 percent compares the delta with the target before compression: a
/// delta of exactly three quarters of the target is refused, and one byte less is kept.
async fn a_delta_of_three_quarters_of_the_target_is_refused() {
    let base = text(10, None);
    let mut found = [false, false];
    for extra in 1..600 {
        let mut target = base[..200].to_vec();
        target.extend(noise(extra as u64, extra));
        let delta = crate::delta::create(&base, &target).unwrap();
        let (four, three) = (delta.len() * 4, target.len() * 3);
        let expected = if four == three {
            Deltified::NotSmaller
        } else if four + 4 == three {
            Deltified::Made
        } else {
            continue;
        };
        let index = usize::from(expected == Deltified::Made);
        if found[index] {
            continue;
        }
        found[index] = true;
        let temp = tempfile::tempdir().unwrap();
        let path = repository(temp.path()).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        put(&mut tx, OLD, &target, true).await;
        put(&mut tx, NEW, &base, true).await;
        let mut budget = Budget::new(limits()).unwrap();
        let mut rewritten = BTreeSet::new();
        assert_eq!(
            tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
                .await
                .unwrap(),
            expected,
            "{extra}"
        );
        tx.rollback().await.unwrap();
    }
    assert_eq!(found, [true, true]);
}

#[tokio::test(flavor = "current_thread")]
/// When the target is an ancestor of the source, as when a file returns to an old
/// content, the first call stores the source in full and makes no delta, as Fossil
/// does. The second call then makes the target a delta of the source, so no loop forms.
async fn a_source_that_depends_on_the_target_is_stored_in_full_first() {
    let temp = tempfile::tempdir().unwrap();
    let path = repository(temp.path()).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let (old, new) = (text(40, None), text(40, Some(3)));
    put(&mut tx, OLD, &old, true).await;
    put(&mut tx, NEW, &new, true).await;
    // The new content is an old version that is a delta of the current one.
    as_delta(&mut tx, NEW, OLD, &new, &old).await;
    let mut budget = Budget::new(limits()).unwrap();
    let mut rewritten = BTreeSet::new();
    assert_eq!(
        tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::Loop
    );
    assert_eq!(rewritten, BTreeSet::from([NEW]));
    assert_eq!(stored(&mut tx, NEW).await.1, None);
    assert_eq!(stored(&mut tx, OLD).await.1, None);
    assert_eq!(
        tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap(),
        Deltified::Made
    );
    assert_eq!(stored(&mut tx, OLD).await.1, Some(NEW));
    tx.prove_rewritten(&rewritten, &mut budget).await.unwrap();
    assert_eq!(read(&mut tx, OLD).await, old);
    assert_eq!(read(&mut tx, NEW).await, new);
    tx.rollback().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
/// A delta or a full copy whose envelope does not fit the stored allowance is not
/// written: the target stays full, and a source in a loop stays a delta.
async fn an_envelope_over_the_stored_allowance_changes_nothing() {
    let (old, new) = (text(40, None), text(40, Some(3)));
    for looped in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let path = repository(temp.path()).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        put(&mut tx, OLD, &old, true).await;
        put(&mut tx, NEW, &new, true).await;
        if looped {
            as_delta(&mut tx, NEW, OLD, &new, &old).await;
        }
        let before = (stored(&mut tx, OLD).await, stored(&mut tx, NEW).await);
        // The reads take the whole stored allowance, so no envelope fits after them.
        let reads = before.0.0.len() as u64 + before.1.0.len() as u64;
        let mut budget = Budget::new(Limits {
            max_total_stored_bytes: if looped { reads * 2 } else { reads },
            ..limits()
        })
        .unwrap();
        let mut rewritten = BTreeSet::new();
        let outcome = tx
            .deltify(OLD, NEW, &mut budget, &mut rewritten)
            .await
            .unwrap();
        assert_eq!(
            outcome,
            if looped {
                Deltified::Loop
            } else {
                Deltified::NotSmaller
            }
        );
        assert!(rewritten.is_empty());
        assert_eq!(
            (stored(&mut tx, OLD).await, stored(&mut tx, NEW).await),
            before
        );
        tx.rollback().await.unwrap();
    }
}

#[tokio::test(flavor = "current_thread")]
/// A loop among the ancestors of the source, a source that is missing and a malformed
/// delta row each refuse the call and latch the transaction. So does a proof of a
/// rewritten artifact that rebuilds other bytes, or that has a private source under a
/// public target. A call after a failure gives the first failure again.
async fn broken_chains_refuse_and_latch() {
    let (old, new) = (text(40, None), text(40, Some(3)));
    let cases = [
        "source loop",
        "missing source",
        "malformed source",
        "wrong proof",
        "private proof",
    ];
    for case in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = repository(temp.path()).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        put(&mut tx, OLD, &old, true).await;
        put(&mut tx, NEW, &new, true).await;
        put(&mut tx, NEW + 1, &text(40, Some(5)), true).await;
        let mut budget = Budget::new(limits()).unwrap();
        let mut rewritten = BTreeSet::new();
        let refused = match case {
            "source loop" => {
                for (rid, source) in [(NEW, NEW + 1), (NEW + 1, NEW)] {
                    tx.execute_bound(
                        "INSERT INTO delta(rid,srcid) VALUES(?1,?2)",
                        vec![Value::Integer(rid), Value::Integer(source)],
                    )
                    .await
                    .unwrap();
                }
                tx.deltify(OLD, NEW, &mut budget, &mut rewritten).await
            }
            "missing source" => tx.deltify(OLD, 77_777, &mut budget, &mut rewritten).await,
            "malformed source" => {
                tx.execute_bound(
                    "INSERT INTO delta(rid,srcid) VALUES(?1,'other')",
                    vec![Value::Integer(OLD)],
                )
                .await
                .unwrap();
                tx.deltify(OLD, NEW, &mut budget, &mut rewritten).await
            }
            "wrong proof" => {
                let mut wrong = old.clone();
                wrong[0] ^= 1;
                as_delta(&mut tx, OLD, NEW, &wrong, &new).await;
                tx.prove_rewritten(&BTreeSet::from([OLD]), &mut budget)
                    .await
                    .map(|()| Deltified::Made)
            }
            _ => {
                as_delta(&mut tx, OLD, NEW, &old, &new).await;
                tx.execute_bound(
                    "DELETE FROM private WHERE rid=?1",
                    vec![Value::Integer(OLD)],
                )
                .await
                .unwrap();
                tx.prove_rewritten(&BTreeSet::from([OLD]), &mut budget)
                    .await
                    .map(|()| Deltified::Made)
            }
        };
        let refused = refused.unwrap_err();
        let expected = match case {
            "source loop" => "content delta cycle",
            "missing source" => "content unavailable",
            "malformed source" => "corrupt delta baseline RID",
            "wrong proof" => "native content hash mismatch",
            _ => "public content has a private delta source",
        };
        assert_eq!(refused.operation, expected, "{case}");
        assert_eq!(
            tx.deltify(OLD, NEW, &mut budget, &mut rewritten)
                .await
                .unwrap_err()
                .operation,
            expected,
            "{case}"
        );
        assert_eq!(
            tx.prove_rewritten(&rewritten, &mut budget)
                .await
                .unwrap_err()
                .operation,
            expected,
            "{case}"
        );
        assert_eq!(
            tx.rollback().await.unwrap_err().operation,
            expected,
            "{case}"
        );
    }
}

#[test]
/// The decoders of a delta source and of a name refuse each malformed row.
fn the_row_decoders_refuse_malformed_rows() {
    assert_eq!(source(&[]).unwrap(), None);
    assert_eq!(source(&[vec![Value::Integer(7)]]).unwrap(), Some(7));
    for rows in [
        vec![vec![Value::Text("7".into())]],
        vec![vec![Value::Integer(7)], vec![Value::Integer(8)]],
    ] {
        assert_eq!(
            source(&rows).unwrap_err().operation,
            "corrupt delta baseline RID"
        );
    }
    assert_eq!(name(&[vec![Value::Text("n".into())]]).unwrap(), "n");
    assert_eq!(
        name(&[vec![Value::Integer(1)]]).unwrap_err().operation,
        "corrupt native content row"
    );
    assert_eq!(name(&[]).unwrap_err().operation, "content unavailable");
}

#[tokio::test(flavor = "current_thread")]
/// A private artifact becomes public and enters `unclustered`. When its delta source is
/// private it is stored in full first, and it reads back; a delta of a public source
/// stays a delta. A full copy over the stored allowance refuses and latches the
/// transaction, and a later call gives the same failure.
async fn a_published_artifact_rebuilds_from_public_artifacts_only() {
    let (old, new) = (text(40, None), text(40, Some(3)));
    for source_private in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let path = repository(temp.path()).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        put(&mut tx, OLD, &old, true).await;
        put(&mut tx, NEW, &new, source_private).await;
        as_delta(&mut tx, OLD, NEW, &old, &new).await;
        let mut budget = Budget::new(limits()).unwrap();
        tx.make_public(OLD, &mut budget).await.unwrap();
        let (_, source) = stored(&mut tx, OLD).await;
        assert_eq!(source, (!source_private).then_some(NEW));
        assert_eq!(read(&mut tx, OLD).await, old);
        let rows = tx
            .query_bound(
                "SELECT (SELECT count(*) FROM private WHERE rid=?1),(SELECT count(*) FROM unclustered WHERE rid=?1),(SELECT count(*) FROM private WHERE rid=?2)",
                vec![Value::Integer(OLD), Value::Integer(NEW)],
            )
            .await
            .unwrap();
        assert_eq!(
            rows,
            vec![vec![
                Value::Integer(0),
                Value::Integer(1),
                Value::Integer(i64::from(source_private))
            ]]
        );
        tx.rollback().await.unwrap();
    }
    // A full artifact needs no rewrite.
    let temp = tempfile::tempdir().unwrap();
    let path = repository(temp.path()).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    put(&mut tx, OLD, &old, true).await;
    let before = stored(&mut tx, OLD).await;
    tx.make_public(OLD, &mut Budget::new(limits()).unwrap())
        .await
        .unwrap();
    assert_eq!(stored(&mut tx, OLD).await, before);
    tx.rollback().await.unwrap();
    // The full copy does not fit the stored allowance that the reads leave.
    let mut tx = store.begin_write().await.unwrap();
    put(&mut tx, OLD, &old, true).await;
    put(&mut tx, NEW, &new, true).await;
    as_delta(&mut tx, OLD, NEW, &old, &new).await;
    let reads = (stored(&mut tx, OLD).await.0.len() + stored(&mut tx, NEW).await.0.len()) as u64;
    let mut budget = Budget::new(Limits {
        max_total_stored_bytes: reads,
        ..limits()
    })
    .unwrap();
    let refused = tx.make_public(OLD, &mut budget).await.unwrap_err();
    assert_eq!(
        refused.operation,
        "an artifact to publish does not fit in full in one stored artifact"
    );
    assert_eq!(
        tx.make_public(OLD, &mut Budget::new(limits()).unwrap())
            .await
            .unwrap_err()
            .operation,
        refused.operation
    );
    assert_eq!(
        tx.rollback().await.unwrap_err().operation,
        refused.operation
    );
}
