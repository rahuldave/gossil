//! Behavior tests of the one chain reader, its cache and the proof of every chain.
//!
//! Each fixture is a repository of the newest catalog with a chain of private
//! versions in the order of Fossil: the newest version is full, and each older one is a
//! delta against the next newer one. Plain SQL writes the chain, so that each
//! fixture can choose its shape and its damage.
use super::*;
use crate::{
    artifact::ParseLimits,
    content_hash,
    storage::{InitializeOptions, LocalOwnerRepository, LocalStore},
};
use std::path::{Path, PathBuf};

/// Repository identity of every fixture.
const REPOSITORY: &str = "0123456789abcdef0123456789abcdef01234567";
/// The length of the long chain, as the chain of 300 that the audit measured in Fossil.
const VERSIONS: usize = 300;
/// The RID of the oldest version. Version `n` has RID `FIRST + n`.
const FIRST: i64 = 1000;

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
fn name(bytes: &[u8]) -> String {
    content_hash::hex(&content_hash::sha3(bytes, 256).unwrap())
}

/// The principal of every fixture.
fn principal() -> Principal {
    Principal {
        repository: REPOSITORY.into(),
        owner: "owner".into(),
    }
}

/// The bytes of one version: 200 lines, and one changed line for each version.
fn version(n: usize) -> Vec<u8> {
    let mut text = String::new();
    for line in 0..200 {
        if line == n % 200 {
            text.push_str(&format!("line {line} changed in version {n}\n"));
        } else {
            text.push_str(&format!("line {line} of the versioned text\n"));
        }
    }
    text.into_bytes()
}

/// Make a repository that holds `count` versions as a chain in the order of Fossil.
/// # Arguments
/// * `dir` - An empty folder.
/// * `count` - The number of versions.
/// # Returns
/// The repository file.
async fn chain(dir: &Path, count: usize) -> PathBuf {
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
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    for n in 0..count {
        let bytes = version(n);
        let stored = if n + 1 == count {
            bytes.clone()
        } else {
            crate::delta::create(&version(n + 1), &bytes).unwrap()
        };
        let rid = FIRST + n as i64;
        tx.execute_bound(
            "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(?1,1,?2,?3,?4)",
            vec![
                Value::Integer(rid),
                Value::Integer(bytes.len() as i64),
                Value::Text(name(&bytes)),
                Value::Blob(compression::pack(&stored, -1).unwrap()),
            ],
        )
        .await
        .unwrap();
        tx.execute_bound(
            "INSERT INTO private(rid) VALUES(?1)",
            vec![Value::Integer(rid)],
        )
        .await
        .unwrap();
        if n + 1 < count {
            tx.execute_bound(
                "INSERT INTO delta(rid,srcid) VALUES(?1,?2)",
                vec![Value::Integer(rid), Value::Integer(rid + 1)],
            )
            .await
            .unwrap();
        }
    }
    tx.commit().await.unwrap();
    path
}

/// Make a repository that holds `count` versions as a tree of deltas.
///
/// Version 0 is full, and version `n` is a delta against version `source(n)`.
/// # Arguments
/// * `dir` - An empty folder.
/// * `count` - The number of versions.
/// * `source` - The source of each version after the first.
/// # Returns
/// The repository file.
async fn tree(dir: &Path, count: usize, source: impl Fn(usize) -> usize) -> PathBuf {
    let path = chain(dir, 1).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    // The chain of one version holds version 0 as a full artifact at FIRST.
    for n in 1..count {
        let bytes = version(n);
        let from = source(n);
        let rid = FIRST + n as i64;
        tx.execute_bound(
            "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(?1,1,?2,?3,?4)",
            vec![
                Value::Integer(rid),
                Value::Integer(bytes.len() as i64),
                Value::Text(name(&bytes)),
                Value::Blob(
                    compression::pack(&crate::delta::create(&version(from), &bytes).unwrap(), -1)
                        .unwrap(),
                ),
            ],
        )
        .await
        .unwrap();
        for sql in [
            "INSERT INTO private(rid) VALUES(?1)",
            "INSERT INTO delta(rid,srcid) VALUES(?1,?2)",
        ] {
            let mut args = vec![Value::Integer(rid)];
            if sql.contains("delta") {
                args.push(Value::Integer(FIRST + from as i64));
            }
            tx.execute_bound(sql, args).await.unwrap();
        }
    }
    tx.commit().await.unwrap();
    path
}

/// Prove a repository, and give the count of deltas or the refusal.
/// # Arguments
/// * `path` - The repository.
/// * `change` - A change to make first, with its arguments, or `None`.
/// # Returns
/// The count of deltas that the proof proved, or its refusal.
async fn prove(path: &Path, change: Option<(&'static str, Vec<Value>)>) -> Result<u64, String> {
    let mut store = LocalStore::open(path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    if let Some((sql, args)) = change {
        tx.execute_bound(sql, args).await.unwrap();
    }
    let mut budget = Budget::new(limits()).unwrap();
    let result = tx
        .prove_content_storage(&mut budget)
        .await
        .map_err(|error| error.operation);
    let _ = tx.rollback().await;
    result
}

/// The sum of the sizes of every version.
fn total(count: usize) -> u64 {
    (0..count).map(|n| version(n).len() as u64).sum()
}

#[tokio::test(flavor = "current_thread")]
/// The oldest of 300 versions reads back through all 299 deltas, with no ceiling on
/// the length of the chain. A walk from the newest version to the oldest applies one
/// delta for each version, so its decoded work is linear in the versions, and a walk
/// in the other order is linear too, through the eighth steps that the cache keeps.
async fn a_chain_of_300_reads_in_linear_work() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), VERSIONS).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let mut alone = Budget::new(limits()).unwrap();
    assert_eq!(
        tx.read_owner_content_budget(&principal(), &name(&version(0)), &mut alone)
            .await
            .unwrap(),
        version(0)
    );
    assert_eq!(alone.visited.len(), VERSIONS);
    // One read rebuilds every version once, and holds no more than linear work.
    assert!(alone.decoded < 4 * total(VERSIONS), "{}", alone.decoded);
    for order in [
        (0..VERSIONS).rev().collect::<Vec<_>>(),
        (0..VERSIONS).collect(),
    ] {
        let mut walk = Budget::new(limits()).unwrap();
        for n in &order {
            assert_eq!(
                tx.read_recording_content_budget(&principal(), &name(&version(*n)), &mut walk)
                    .await
                    .unwrap(),
                version(*n)
            );
        }
        // Without the cache, either walk rebuilds about 45,000 versions. With it, each
        // read rebuilds at most eight, so the work stays within a small multiple of
        // the bytes of the versions, plus the fixed admission reservations.
        assert!(
            walk.decoded < 40 * total(VERSIONS),
            "{order:?}: {}",
            walk.decoded
        );
    }
    tx.rollback().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
/// The proof rebuilds the chain of 300 outward from its full version, counts 299
/// deltas and reads each version once.
async fn the_proof_rebuilds_a_chain_of_300_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), VERSIONS).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let mut budget = Budget::new(limits()).unwrap();
    assert_eq!(
        tx.prove_content_storage(&mut budget).await.unwrap(),
        VERSIONS as u64 - 1
    );
    // Each version is rebuilt once, besides the empty root. The work was 1.02 times
    // the bytes of the versions.
    assert!(
        budget.decoded < total(VERSIONS) * 9 / 8,
        "{}",
        budget.decoded
    );
    tx.rollback().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
/// The proof refuses each broken chain with its fixed message, and latches it.
async fn the_proof_refuses_each_broken_chain() {
    let wrong = {
        let mut bytes = version(0);
        bytes[0] ^= 1;
        compression::pack(&crate::delta::create(&version(1), &bytes).unwrap(), -1).unwrap()
    };
    let cases: Vec<(&str, Vec<Value>, &str)> = vec![
        (
            "INSERT INTO delta(rid,srcid) VALUES(?1,?2)",
            vec![Value::Integer(FIRST + 3), Value::Integer(FIRST)],
            "content delta cycle",
        ),
        (
            "UPDATE delta SET srcid=?1 WHERE rid=?2",
            vec![Value::Integer(FIRST), Value::Integer(FIRST)],
            "content delta cycle",
        ),
        (
            "UPDATE delta SET srcid=?1 WHERE rid=?2",
            vec![Value::Integer(99_999), Value::Integer(FIRST)],
            "content delta source unavailable",
        ),
        (
            "UPDATE blob SET size=-1 WHERE rid=?1 AND ?2",
            vec![Value::Integer(FIRST + 1), Value::Integer(1)],
            "content delta target unavailable",
        ),
        (
            "INSERT INTO delta(rid,srcid) VALUES(?1,?2)",
            vec![Value::Integer(99_999), Value::Integer(FIRST)],
            "content delta target unavailable",
        ),
        (
            "UPDATE delta SET srcid=?1 WHERE rid=?2",
            vec![Value::Text("other".into()), Value::Integer(FIRST)],
            "corrupt delta baseline RID",
        ),
        (
            "DELETE FROM private WHERE rid=?1 AND ?2",
            vec![Value::Integer(FIRST), Value::Integer(1)],
            "public content has a private delta source",
        ),
        (
            "UPDATE blob SET content=?1 WHERE rid=?2",
            vec![Value::Blob(wrong), Value::Integer(FIRST)],
            "native content hash mismatch",
        ),
        (
            "UPDATE blob SET size=size+1 WHERE rid=?1 AND ?2",
            vec![Value::Integer(FIRST), Value::Integer(1)],
            "native content size mismatch",
        ),
        (
            "UPDATE blob SET content=NULL WHERE rid=?1 AND ?2",
            vec![Value::Integer(FIRST + 2), Value::Integer(1)],
            "corrupt native content row",
        ),
        (
            "UPDATE blob SET content=?1 WHERE rid=?2",
            vec![
                Value::Blob(vec![0, 0, 0, 1, 0xff]),
                Value::Integer(FIRST + 2),
            ],
            "native content envelope: ",
        ),
        (
            "UPDATE blob SET content=?1 WHERE rid=?2",
            vec![
                Value::Blob(compression::pack(b"not a delta", -1).unwrap()),
                Value::Integer(FIRST + 2),
            ],
            "native content delta: ",
        ),
    ];
    for (change, params, message) in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = chain(temp.path(), 4).await;
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        tx.execute_bound(change, params).await.unwrap();
        let mut budget = Budget::new(limits()).unwrap();
        let refused = tx.prove_content_storage(&mut budget).await.unwrap_err();
        assert!(
            refused.operation.starts_with(message),
            "{change}: {}",
            refused.operation
        );
        // The failure latches, so a second call gives it again without SQL.
        assert_eq!(
            tx.prove_content_storage(&mut budget)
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
}

#[tokio::test(flavor = "current_thread")]
/// The proof refuses an artifact whose size passes the output ceiling before it
/// unpacks it, and an envelope over the stored ceiling.
async fn the_proof_keeps_the_ceilings_of_one_artifact() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), 4).await;
    for (bounds, message) in [
        (
            Limits {
                max_output_bytes: 100,
                ..limits()
            },
            "content output limit",
        ),
        (
            Limits {
                max_stored_bytes: 8,
                ..limits()
            },
            "stored content limit",
        ),
    ] {
        let mut store = LocalStore::open(&path).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let mut budget = Budget::new(bounds).unwrap();
        assert_eq!(
            tx.prove_content_storage(&mut budget)
                .await
                .unwrap_err()
                .operation,
            message
        );
        tx.rollback().await.unwrap_err();
    }
}

#[tokio::test(flavor = "current_thread")]
/// A missing proof row reads as unavailable, and the RID decoder takes one integer only.
async fn the_proof_rows_are_exact() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), 2).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let mut budget = Budget::new(limits()).unwrap();
    assert_eq!(
        tx.prove_artifact(99_999, None, &mut budget)
            .await
            .unwrap_err()
            .operation,
        "content unavailable"
    );
    tx.rollback().await.unwrap();
    assert_eq!(proof_rid(&[Value::Integer(7)]).unwrap(), 7);
    for row in [
        vec![],
        vec![Value::Text("7".into())],
        vec![Value::Integer(1); 2],
    ] {
        assert_eq!(
            proof_rid(&row).unwrap_err().operation,
            "corrupt native content row"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
/// A read refuses a loop and a link whose size passes the output ceiling before it
/// loads any envelope, and a cached copy serves only the same name and size.
async fn a_read_refuses_loops_and_oversized_links_first() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), 4).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    tx.execute_bound(
        "UPDATE delta SET srcid=?1 WHERE rid=?2",
        vec![Value::Integer(FIRST), Value::Integer(FIRST + 2)],
    )
    .await
    .unwrap();
    let refused = tx
        .read_owner_content_budget(
            &principal(),
            &name(&version(0)),
            &mut Budget::new(limits()).unwrap(),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.operation, "content delta cycle or invalid RID");
    tx.rollback().await.unwrap_err();
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let mut small = Budget::new(Limits {
        max_output_bytes: version(0).len() as u32 - 1,
        ..limits()
    })
    .unwrap();
    let refused = tx
        .read_owner_content_budget(&principal(), &name(&version(0)), &mut small)
        .await
        .unwrap_err();
    assert_eq!(refused.operation, "content output limit");
    // The size check comes before the stored envelope of the link is charged.
    assert_eq!(small.stored, 0);
    tx.rollback().await.unwrap_err();
}

#[test]
/// The cache keeps the newest entries within its count and bytes, keeps no entry over
/// an eighth of its bytes, and serves only a matching name and size.
fn the_cache_keeps_recent_matching_entries_within_its_ceilings() {
    let mut cache = Cache::with_ceilings(3, 80);
    for rid in 1..=4 {
        cache.insert(rid, &format!("h{rid}"), &[rid as u8; 10]);
    }
    // The oldest entry left for the fourth.
    assert!(cache.get(1, "h1", 10).is_none());
    assert_eq!(cache.get(2, "h2", 10), Some(&[2_u8; 10][..]));
    // A use makes an entry the newest, so the next insert drops entry 3.
    cache.insert(5, "h5", &[5; 10]);
    assert!(cache.get(3, "h3", 10).is_none());
    assert!(cache.get(2, "h2", 10).is_some());
    // A different name or size of the same RID misses.
    assert!(cache.get(2, "other", 10).is_none());
    assert!(cache.get(2, "h2", 11).is_none());
    // An entry over an eighth of the bytes is not kept.
    cache.insert(6, "h6", &[6; 11]);
    assert!(cache.get(6, "h6", 11).is_none());
    assert_eq!(cache.entries.len(), 3);
    // The bytes ceiling drops old entries too.
    let mut cache = Cache::with_ceilings(100, 80);
    for rid in 1..=9 {
        cache.insert(rid, "h", &[0; 10]);
    }
    assert_eq!(cache.bytes, 80);
    assert!(cache.get(1, "h", 10).is_none());
    // A new copy of the same RID replaces the old one and its bytes.
    cache.insert(9, "h", &[1; 5]);
    assert_eq!(cache.bytes, 75);
    assert_eq!(cache.get(9, "h", 5), Some(&[1_u8; 5][..]));
    let fossil = Cache::default();
    assert_eq!(
        (fossil.max_entries, fossil.max_bytes),
        (CACHE_ENTRIES, CACHE_BYTES)
    );
}

#[test]
/// The availability walk refuses a repeated RID, and has no ceiling on its length.
fn the_availability_walk_refuses_only_a_repeat() {
    let mut seen = BTreeSet::new();
    for rid in 1..=1000 {
        visit_availability(&mut seen, rid).unwrap();
    }
    assert_eq!(
        visit_availability(&mut seen, 500).unwrap_err().operation,
        "content delta cycle"
    );
}

#[tokio::test(flavor = "current_thread")]
/// The proof reads the deltas of one source in pages of 256. It proves each of 300
/// deltas against one source, and refuses a broken one on the second page.
async fn the_proof_reads_the_deltas_of_a_source_in_pages() {
    let temp = tempfile::tempdir().unwrap();
    let path = tree(temp.path(), VERSIONS, |_| 0).await;
    assert_eq!(prove(&path, None).await, Ok(VERSIONS as u64 - 1));
    // The pages go from the highest RID down, so RID FIRST+1 is on the second page.
    let wrong = compression::pack(b"not a delta", -1).unwrap();
    assert!(
        prove(
            &path,
            Some((
                "UPDATE blob SET content=?1 WHERE rid=?2",
                vec![Value::Blob(wrong), Value::Integer(FIRST + 1)],
            )),
        )
        .await
        .unwrap_err()
        .starts_with("native content delta: ")
    );
}

#[tokio::test(flavor = "current_thread")]
/// The proof keeps at most `PROOF_HELD_BYTES` of the sources that wait, 16,384 in the
/// unit tests, besides the source of the next delta. In a tree of deltas two deep it
/// drops sources and reads them again, and still proves each delta and refuses a
/// broken one under a dropped source.
async fn the_proof_drops_and_reads_again_the_sources_of_a_deep_tree() {
    let temp = tempfile::tempdir().unwrap();
    // Each version has two deltas against it, so the stack holds one source of each
    // level, and each version is about 6,600 bytes.
    let count = 63;
    let path = tree(temp.path(), count, |n| (n - 1) / 2).await;
    assert_eq!(prove(&path, None).await, Ok(count as u64 - 1));
    // Each source that the proof dropped is read again through its chain, so the proof
    // decodes 1.29 times the bytes of the versions. A proof that dropped no source
    // decoded 1.03 times those bytes.
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let mut budget = Budget::new(limits()).unwrap();
    tx.prove_content_storage(&mut budget).await.unwrap();
    tx.rollback().await.unwrap();
    drop(store);
    assert!(
        budget.decoded > total(count) * 6 / 5,
        "{} of {}",
        budget.decoded,
        total(count)
    );
    let mut bytes = version(1);
    bytes[0] ^= 1;
    let wrong = compression::pack(&crate::delta::create(&version(0), &bytes).unwrap(), -1).unwrap();
    for rid in [FIRST + 1, FIRST + count as i64 - 1] {
        let change = if rid == FIRST + 1 {
            (
                "UPDATE blob SET content=?1 WHERE rid=?2",
                vec![Value::Blob(wrong.clone()), Value::Integer(rid)],
            )
        } else {
            (
                "UPDATE blob SET size=size+1 WHERE rid=?2 AND ?1",
                vec![Value::Integer(1), Value::Integer(rid)],
            )
        };
        let refused = prove(&path, Some(change)).await.unwrap_err();
        assert!(
            refused == "native content hash mismatch" || refused == "native content size mismatch",
            "{rid}: {refused}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
/// The proof reads the deltas of a source from the highest RID down. A delta whose RID
/// is the largest integer is read too, and the proof admits it.
async fn the_proof_reads_a_delta_at_the_largest_rid() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), 2).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    for sql in [
        "UPDATE blob SET rid=?1 WHERE rid=?2",
        "UPDATE private SET rid=?1 WHERE rid=?2",
        "UPDATE delta SET rid=?1 WHERE rid=?2",
    ] {
        tx.execute_bound(sql, vec![Value::Integer(i64::MAX), Value::Integer(FIRST)])
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    drop(store);
    assert_eq!(prove(&path, None).await, Ok(1));
}

#[tokio::test(flavor = "current_thread")]
/// The proof reads the full artifacts in pages of 256. It proves 300 of them, and
/// refuses a broken one on the second page.
async fn the_proof_reads_the_full_artifacts_in_pages() {
    let temp = tempfile::tempdir().unwrap();
    let path = chain(temp.path(), 1).await;
    let mut store = LocalStore::open(&path).await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    for n in 1..VERSIONS {
        let bytes = version(n);
        tx.execute_bound(
            "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(?1,1,?2,?3,?4)",
            vec![
                Value::Integer(FIRST + n as i64),
                Value::Integer(bytes.len() as i64),
                Value::Text(name(&bytes)),
                Value::Blob(compression::pack(&bytes, -1).unwrap()),
            ],
        )
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    drop(store);
    assert_eq!(prove(&path, None).await, Ok(0));
    assert_eq!(
        prove(
            &path,
            Some((
                "UPDATE blob SET size=size+1 WHERE rid=?2 AND ?1",
                vec![
                    Value::Integer(1),
                    Value::Integer(FIRST + VERSIONS as i64 - 1)
                ],
            )),
        )
        .await,
        Err("native content size mismatch".into())
    );
    // Content that is absent or stored as text is not an envelope.
    for kind in ["NULL", "'text'"] {
        let sql = if kind == "NULL" {
            "UPDATE blob SET content=NULL WHERE rid=?1"
        } else {
            "UPDATE blob SET content='text' WHERE rid=?1"
        };
        assert_eq!(
            prove(
                &path,
                Some((sql, vec![Value::Integer(FIRST + VERSIONS as i64 - 1)])),
            )
            .await,
            Err("corrupt native content row".into()),
            "{kind}"
        );
    }
}
