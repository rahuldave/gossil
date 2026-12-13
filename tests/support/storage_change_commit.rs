//! Hold the unit controls of the point that `gos v commit` writes. They check that a fault
//! at each phase of the commit, the write of the point included, rolls back every table,
//! that a commit writes the version, the point and the check-in that the full proof admits,
//! and that the choice of the change refuses each bad request before any write.
use super::super::recording::{FailAt, RecordingPhase};
use super::*;
use crate::storage::{
    ChangeSource, ChangeStart, CommitOptions, InitializeOptions, IssueLimits, Limits,
    LocalOwnerRepository, PointMember, PrivateIssueRequest, PrivateRecordingOutcome,
    PrivateRecordingRequest, TrackingLimits,
};
use serde_json::json;

/// The repository ID of the fixture host.
const HOST: &str = "0123456789abcdef0123456789abcdef01234567";

/// The key of the fixture change.
const CHANGE: &str = "qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq";

/// Give the Gest ID of the fixture task.
fn task() -> String {
    "t".repeat(32)
}

/// Supply finite ceilings that every fixture fits.
fn limits() -> IssueLimits {
    IssueLimits {
        admission: AdmissionLimits {
            content: Limits {
                max_stored_bytes: 1 << 20,
                max_output_bytes: 1 << 20,
                max_total_stored_bytes: 64 << 20,
                max_total_decoded_bytes: 256 << 20,
            },
            parser: crate::artifact::ParseLimits {
                input_bytes: 4 << 20,
                cards: 65536,
                owned_bytes: 16 << 20,
                entries: 8192,
            },
        },
        sql_rows: 100_000,
        sql_bytes: 64 << 20,
    }
}

/// Supply finite tracking ceilings that every fixture fits.
fn tracking() -> TrackingLimits {
    TrackingLimits {
        paths: 64,
        path_bytes: 4096,
        components: 32,
        retained_bytes: 1 << 20,
        io_buffer_bytes: 1024,
    }
}

/// Give a fixture date, `seconds` after noon of 2026-11-18.
fn date(seconds: i128) -> NativeDate {
    let noon = NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
    NativeDate::from_epoch_nanos(noon.epoch_nanos() + seconds * 1_000_000_000).unwrap()
}

/// Create a repository with one project, one task, a working copy `work` that tracks `a`,
/// and the native change of the task as the current change of the working copy.
/// # Arguments
/// * `temp` - The folder of the fixture.
/// # Returns
/// The admitted owner and the view of the working copy.
async fn repository(
    temp: &std::path::Path,
) -> (LocalOwnerRepository, crate::storage::CheckoutView) {
    let b = limits().admission;
    let root = temp.join("root");
    std::fs::create_dir(&root).unwrap();
    let root = std::fs::canonicalize(root).unwrap();
    std::fs::write(root.join("a"), b"payload").unwrap();
    let mut owner = LocalOwnerRepository::initialize(
        &temp.join("repo"),
        InitializeOptions {
            repository_id: HOST,
            owner_id: "owner",
            date: "2026-11-17T00:00:00",
            user: b"Owner",
            password: "secret",
            sha1: false,
            content_limits: b.content,
            parse_limits: b.parser,
        },
    )
    .await
    .unwrap();
    let view = owner.register_checkout("work", &root, b).await.unwrap();
    let stamp = json!("2026-11-18T12:00:00Z");
    let project = crate::gest_project_values::project_from_values(
        crate::gest_project_values::ProjectValueInputs {
            gest_id: json!("k".repeat(32)),
            archived_at: json!(null),
            created_at: stamp.clone(),
            updated_at: stamp.clone(),
        },
    )
    .unwrap();
    let bytes = crate::gest_ticket::project_creation_bytes(
        &project,
        b"0000000000000000000000000000000000000001",
        b"agent",
        date(0),
        65_536,
    )
    .unwrap();
    owner
        .create_private_issue(PrivateIssueRequest { artifact: &bytes }, limits())
        .await
        .unwrap();
    let values =
        crate::gest_task_values::task_from_values(crate::gest_task_values::TaskValueInputs {
            gest_id: json!(task()),
            project_id: json!("k".repeat(32)),
            title: json!("Fix the parser"),
            priority: json!(1),
            status: json!("open"),
            description: json!(""),
            assigned_to: json!(null),
            metadata: json!({}),
            resolved_at: json!(null),
            created_at: stamp.clone(),
            updated_at: stamp,
        })
        .unwrap();
    let bytes = crate::task_ticket::task_creation_bytes(
        &values,
        b"0000000000000000000000000000000000000002",
        b"agent",
        date(1),
        65_536,
    )
    .unwrap();
    owner
        .create_private_issue(PrivateIssueRequest { artifact: &bytes }, limits())
        .await
        .unwrap();
    let source = ChangeSource::Native {
        checkout_id: "work".into(),
    };
    let stamp = json!("2026-11-18T12:00:10Z");
    let id = task();
    owner
        .start_change(
            ChangeStart {
                task: &id,
                source: &source,
                key: CHANGE,
                ticket: "00000000000000000000000000000000000000c1",
                relation: "rrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrq",
                date: date(10),
                stamp: &stamp,
                user: "agent",
            },
            limits(),
        )
        .await
        .unwrap();
    let view = owner
        .add_files("work", &["a"], &view, b, tracking())
        .await
        .unwrap();
    (owner, view)
}

/// Read every table through the owner's own connection.
async fn snapshot(owner: &mut LocalOwnerRepository) -> Vec<(String, Vec<Vec<Value>>)> {
    let mut tx = owner.store.begin_write().await.unwrap();
    let names = tx
        .query("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .await
        .unwrap();
    let mut all = Vec::new();
    for row in names {
        let Some(Value::Text(name)) = row.first() else {
            panic!("a table name: {row:?}")
        };
        let mut values = tx.query(&format!("SELECT * FROM {name}")).await.unwrap();
        values.sort_by_key(|row| format!("{row:?}"));
        all.push((name.clone(), values));
    }
    tx.commit().await.unwrap();
    all
}

/// Give the request of one commit of the fixture.
fn request(view: &crate::storage::CheckoutView) -> PrivateRecordingRequest<'_> {
    PrivateRecordingRequest {
        clock: None,
        hash_every_file: false,
        expected: view,
        paths: &["a"],
        actor: b"Owner",
        comment: b"one",
        date: b"2026-11-20T00:00:01",
    }
}

/// Give the options of a commit that writes the point of the current change, or of
/// `named`.
fn options(named: Option<crate::storage::NamedChange<'_>>) -> CommitOptions<'_> {
    CommitOptions {
        change: Some(crate::storage::CommitChange {
            named,
            relation: "rrrrrrrrrrrrrrrrrrrrrrrrrrrrrrrs",
            date: date(30),
        }),
        ..CommitOptions::default()
    }
}

/// A fault at each phase of a commit with a current change, the write of the point
/// included, rolls back every table. Without a fault the commit writes the native version,
/// the point and the check-in, and the full proof admits them.
#[tokio::test]
async fn a_commit_point_rolls_back_at_each_phase_and_the_proof_admits_it() {
    let b = limits().admission;
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, view) = repository(temp.path()).await;
    let before = snapshot(&mut owner).await;
    for phase in [
        RecordingPhase::Receipt,
        RecordingPhase::Payloads,
        RecordingPhase::Manifest,
        RecordingPhase::Projections,
        RecordingPhase::Inventory,
        RecordingPhase::Heads,
        RecordingPhase::Fingerprint,
        RecordingPhase::Deltas,
        RecordingPhase::Point,
        RecordingPhase::Poststate,
    ] {
        let fail = FailAt::new(phase);
        let error = owner
            .commit_with_options("work", request(&view), options(None), b, tracking())
            .await
            .unwrap_err();
        drop(fail);
        assert_eq!(error.operation, "injected recording failure", "{phase:?}");
        assert_eq!(snapshot(&mut owner).await, before, "{phase:?}");
    }
    let outcome = owner
        .commit_with_options("work", request(&view), options(None), b, tracking())
        .await
        .unwrap();
    let PrivateRecordingOutcome::Recorded {
        native_name,
        private,
        point: Some(point),
        ..
    } = outcome
    else {
        panic!("a recorded commit with a point: {outcome:?}")
    };
    assert!(!private);
    assert_eq!(point.change, CHANGE);
    assert_eq!(
        point.point.members,
        vec![
            PointMember::Version {
                backend: "native".into(),
                oid: native_name.clone(),
            },
            PointMember::Checkin {
                compartment: "main".into(),
                checkin: native_name.clone(),
            },
            PointMember::State { task: task() },
        ]
    );
    owner.verify(b).await.unwrap();
    // The version, the point and their carriers are private. Only the check-in, its
    // manifest and the file are public.
    let mut tx = owner.store.begin_write().await.unwrap();
    let held = tx
        .query(&format!(
            "SELECT (SELECT count(*) FROM blob WHERE rid NOT IN(SELECT rid FROM private)),(SELECT count(*) FROM blob b JOIN private p USING(rid) WHERE b.uuid='{}')",
            point.point.payload
        ))
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(held, vec![vec![Value::Integer(3), Value::Integer(1)]]);
}

/// A commit with no change and a working copy with no current change writes no point, and
/// the choice of the change refuses a key of no change, a change of a task that is done,
/// and a change for the snapshot of `bind --head`, before any write.
#[tokio::test]
async fn the_choice_of_the_change_refuses_each_bad_request() {
    let b = limits().admission;
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, view) = repository(temp.path()).await;
    let before = snapshot(&mut owner).await;
    let named = |key, live| Some(crate::storage::NamedChange { key, live });
    for (options, expected) in [
        (
            options(named("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", false)),
            "no change has the key",
        ),
        (
            CommitOptions {
                compartments_only: true,
                ..options(None)
            },
            "writes no point of its own",
        ),
    ] {
        let error = owner
            .commit_with_options("work", request(&view), options, b, tracking())
            .await
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{expected}: {error}");
        assert_eq!(snapshot(&mut owner).await, before, "{expected}");
    }
    // A done change named through its task is refused; by its key it is taken.
    let mut tx = owner.store.begin_write().await.unwrap();
    tx.execute_bound(
        "INSERT INTO g_change_done(scope_key,payload_hash,change_key,versions) VALUES('combined',?1,?2,'[]')",
        vec![Value::Text("f".repeat(64)), Value::Text(CHANGE.into())],
    )
    .await
    .unwrap();
    let mut work = Budget::new(b.content).unwrap();
    let error = tx
        .commit_change(
            &owner.principal,
            "work",
            &options(named(CHANGE, true)).change.unwrap(),
            &mut work,
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("is done"), "{error}");
    let taken = tx
        .commit_change(
            &owner.principal,
            "work",
            &options(named(CHANGE, false)).change.unwrap(),
            &mut work,
        )
        .await
        .unwrap();
    assert_eq!(taken.map(|(key, _)| key).as_deref(), Some(CHANGE));
    // With no current change, a commit names no change.
    tx.execute_bound("DELETE FROM g_current_change", vec![])
        .await
        .unwrap();
    let none = tx
        .commit_change(
            &owner.principal,
            "work",
            &options(None).change.unwrap(),
            &mut work,
        )
        .await
        .unwrap();
    assert!(none.is_none());
    // A native version of a hash that names no check-in has no facts of a check-in.
    let native = crate::change_record::Source {
        backend: crate::change_record::Backend::Native,
        repository_id: HOST.into(),
    };
    let version = crate::change_record::ChangeVersion {
        change_id: crate::change_record::EntityId {
            key: CHANGE.into(),
            repository_id: HOST.into(),
            ticket_uuid: "00000000000000000000000000000000000000c1".into(),
        },
        resolution: None,
        commit: crate::change_record::CommitRef {
            algorithm: native_algorithm(&"a".repeat(64)),
            oid: "a".repeat(64),
            source_repository: native,
        },
        actual_parents: Vec::new(),
        supersedes: Vec::new(),
    };
    assert!(
        tx.native_commit(&version, 64, &mut work)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        native_algorithm(&"a".repeat(40)),
        crate::change_record::CommitAlgorithm::Sha1
    ));
    tx.rollback().await.unwrap();
    let outcome = owner
        .commit_with_options(
            "work",
            request(&view),
            CommitOptions::default(),
            b,
            tracking(),
        )
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        PrivateRecordingOutcome::Recorded { point: None, .. }
    ));
    owner.verify(b).await.unwrap();
}
