//! Hold the unit controls of `start_change` and `find_changes`. They check the write of
//! the implicit change of a task, its reuse, the refusal of two live changes, and the
//! refusal by the full proof and by each write of each changed row of a change.
use super::*;
use crate::storage::{
    InitializeOptions, Limits, PrivateIssueRequest, PrivateRecordWrite, SourceLocation,
};
use serde_json::json;

/// The repository ID of the fixture host.
const HOST: &str = "0123456789abcdef0123456789abcdef01234567";

/// The K of the fixture project.
const PROJECT_K: &str = "0000000000000000000000000000000000000001";

/// The K of the fixture task.
const TASK_K: &str = "0000000000000000000000000000000000000002";

/// The K of the fixture registry entry.
const ENTRY_K: &str = "0000000000000000000000000000000000000003";

/// The location of the fixture registry entry.
const LOCATION: &str = "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz";

/// Give the Gest ID of the fixture task.
fn task() -> String {
    "t".repeat(32)
}

/// Give the registry ID of the fixture entry.
fn entry() -> String {
    "m".repeat(32)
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

/// Give a fixture date, `seconds` after noon of 2026-11-18.
fn date(seconds: i128) -> NativeDate {
    let noon = NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
    NativeDate::from_epoch_nanos(noon.epoch_nanos() + seconds * 1_000_000_000).unwrap()
}

/// Create a repository with one project, one task and one Git registry entry with one
/// location.
/// # Arguments
/// * `path` - The absent repository file.
/// # Returns
/// The admitted owner.
async fn repository(path: &std::path::Path) -> LocalOwnerRepository {
    let b = limits().admission;
    let mut owner = LocalOwnerRepository::initialize(
        path,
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
        PROJECT_K.as_bytes(),
        b"agent",
        date(0),
        65_536,
    )
    .unwrap();
    owner
        .create_private_issue(PrivateIssueRequest { artifact: &bytes }, limits())
        .await
        .unwrap();
    let task =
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
            updated_at: stamp.clone(),
        })
        .unwrap();
    let bytes = crate::task_ticket::task_creation_bytes(
        &task,
        TASK_K.as_bytes(),
        b"agent",
        date(1),
        65_536,
    )
    .unwrap();
    owner
        .create_private_issue(PrivateIssueRequest { artifact: &bytes }, limits())
        .await
        .unwrap();
    let declaration = Record::Compartment(crate::change_record::CompartmentDeclaration {
        registry: EntityId {
            key: entry(),
            repository_id: HOST.into(),
            ticket_uuid: ENTRY_K.into(),
        },
        backend: Backend::Git,
        role: crate::change_record::Role::Code,
        object_format: Some(crate::change_record::ObjectFormat::Sha1),
        anchor_commits: vec!["1".repeat(40)],
    });
    let hash = payload_hash(&encode_checked(&declaration).unwrap());
    let artifact = crate::gest_artifact_values::artifact_from_values(
        crate::gest_artifact_values::ArtifactValueInputs {
            gest_id: json!(entry()),
            project_id: json!("k".repeat(32)),
            title: json!("web"),
            body: json!(""),
            metadata: json!({}),
            archived_at: json!(null),
            created_at: stamp.clone(),
            updated_at: stamp,
        },
    )
    .unwrap();
    let creation = crate::gest_ticket::registry_creation_bytes(
        &artifact,
        &hash,
        ENTRY_K.as_bytes(),
        b"agent",
        date(2),
        65_536,
    )
    .unwrap();
    owner
        .write_private_records(
            PrivateRecordWrite {
                entities: &[creation],
                records: &[declaration],
                date: date(2),
                user: "agent",
                locations: &[SourceLocation {
                    location_id: LOCATION.into(),
                    registry_id: entry(),
                    root_path_hex: crate::storage::to_hex(b"/src/web"),
                    common_dir_hex: crate::storage::to_hex(b"/src/web/.git"),
                    device: "53".into(),
                    inode: "1234".into(),
                }],
                defaults: &[],
            },
            limits(),
        )
        .await
        .unwrap();
    owner
}

/// Give the Git source of the fixture entry at its location.
fn git() -> ChangeSource {
    ChangeSource::Git {
        registry_id: entry(),
        location_id: LOCATION.into(),
    }
}

/// Give a request to start the change of a task.
/// # Arguments
/// * `source` - The source.
/// * `keys` - The key, the K and the relation ID of a new change.
/// * `stamp` - The JSON stamp of the date.
/// * `task` - The Gest ID of the task.
/// # Returns
/// The request, dated 10 seconds after noon.
fn request<'a>(
    source: &'a ChangeSource,
    keys: &'a (String, String, String),
    stamp: &'a serde_json::Value,
    task: &'a str,
) -> ChangeStart<'a> {
    ChangeStart {
        task,
        source,
        key: &keys.0,
        ticket: &keys.1,
        relation: &keys.2,
        date: date(10),
        stamp,
        user: "agent",
    }
}

/// Give the key, the K and the relation ID of a new change.
fn keys(letter: &str, k: &str) -> (String, String, String) {
    (letter.repeat(32), k.into(), "r".repeat(31) + letter)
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
        let name = row[0].as_text().unwrap().clone();
        let mut values = tx
            .query(&format!("SELECT * FROM \"{name}\""))
            .await
            .unwrap();
        values.sort_by_key(|row| format!("{row:?}"));
        all.push((name, values));
    }
    tx.rollback().await.unwrap();
    all
}

/// Change the stored rows with fixture SQL.
/// # Returns
/// False when a constraint of the schema refuses the change, which then writes nothing.
async fn tamper(owner: &mut LocalOwnerRepository, sql: &str) -> bool {
    let mut tx = owner.store.begin_write().await.unwrap();
    for statement in sql.split(';') {
        if let Err(error) = tx.execute(statement).await {
            assert!(error.to_string().contains("constraint failed"), "{error}");
            // The failed statement may have ended the transaction already.
            let _ = tx.rollback().await;
            return false;
        }
    }
    match tx.commit().await {
        Ok(()) => true,
        Err(error) => {
            assert!(error.to_string().contains("constraint failed"), "{error}");
            false
        }
    }
}

/// The first start writes the change, its declaration and its link, and makes it current.
/// The second takes it and writes no record. The full proof admits both, and the reads
/// give the change by its key, a prefix and its task.
#[tokio::test]
async fn start_makes_a_change_then_takes_it() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let source = git();
    let stamp = json!("2026-11-18T12:00:10Z");
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let task = task();
    let made = owner
        .start_change(request(&source, &first, &stamp, &task), limits())
        .await
        .unwrap();
    assert_eq!(made, ChangeStarted::Made(first.0.clone()));
    owner.verify(limits().admission).await.unwrap();
    let after = snapshot(&mut owner).await;
    let second = keys("p", "00000000000000000000000000000000000000c2");
    let taken = owner
        .start_change(request(&source, &second, &stamp, &task), limits())
        .await
        .unwrap();
    assert_eq!(taken, ChangeStarted::Current(first.0.clone()));
    assert_eq!(snapshot(&mut owner).await, after);
    let expected = ChangeEntry {
        key: first.0.clone(),
        ticket: first.1.clone(),
        backend: "git".into(),
        repository_id: entry(),
        label: Some("web".into()),
        tasks: vec![task.clone()],
    };
    for query in [
        ChangeQuery::Key(&first.0),
        ChangeQuery::Key("qq"),
        ChangeQuery::Task {
            task: &task,
            source: &source,
        },
    ] {
        let found = owner.find_changes(query, limits().admission).await.unwrap();
        assert_eq!(found, vec![expected.clone()]);
    }
    // No change of the native history, and no key that starts with p.
    let native = ChangeSource::Native {
        checkout_id: "work".into(),
    };
    let none = owner
        .find_changes(
            ChangeQuery::Task {
                task: &task,
                source: &native,
            },
            limits().admission,
        )
        .await
        .unwrap();
    assert!(none.is_empty());
    let none = owner
        .find_changes(ChangeQuery::Key("p"), limits().admission)
        .await
        .unwrap();
    assert!(none.is_empty());
    let bad = owner
        .find_changes(ChangeQuery::Key("ABC"), limits().admission)
        .await
        .unwrap_err();
    assert!(bad.to_string().contains("not letters from k to z"), "{bad}");
}

/// A task with two live changes for one source gets neither, and the call writes nothing.
#[tokio::test]
async fn two_live_changes_are_refused_with_their_keys() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let source = git();
    let stamp = json!("2026-11-18T12:00:10Z");
    let task = task();
    let first = keys("q", "00000000000000000000000000000000000000c1");
    owner
        .start_change(request(&source, &first, &stamp, &task), limits())
        .await
        .unwrap();
    // A second change of the same task and source, written by the writer of a new change,
    // as a sync of a second history could bring one.
    let second = keys("p", "00000000000000000000000000000000000000c2");
    let mut budget = Budget::new(limits().admission.content).unwrap();
    let mut parse = ParseWork::new(limits().admission.parser).unwrap();
    let mut sql = SqlWork {
        rows: 100_000,
        bytes: 64 << 20,
    };
    let mut tx = owner.store.begin_write().await.unwrap();
    let mut late = request(&source, &second, &stamp, &task);
    late.date = date(20);
    tx.write_change(
        &owner.principal,
        &late,
        TASK_K,
        limits(),
        (&mut budget, &mut parse, &mut sql),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    owner.verify(limits().admission).await.unwrap();
    let third = keys("o", "00000000000000000000000000000000000000c3");
    let several = owner
        .start_change(request(&source, &third, &stamp, &task), limits())
        .await
        .unwrap();
    assert_eq!(
        several,
        ChangeStarted::Several(vec![second.0.clone(), first.0.clone()])
    );
    // The first call admitted the write of the second change, which moved the mark of
    // admission. A second call writes nothing at all.
    let before = snapshot(&mut owner).await;
    let again = owner
        .start_change(request(&source, &third, &stamp, &task), limits())
        .await
        .unwrap();
    assert_eq!(again, several);
    assert_eq!(snapshot(&mut owner).await, before);
}

/// The call refuses a task that the repository lacks and a location that it does not
/// register, and writes nothing.
#[tokio::test]
async fn start_refuses_an_unknown_task_or_location() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let before = snapshot(&mut owner).await;
    let stamp = json!("2026-11-18T12:00:10Z");
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let source = git();
    let other = "u".repeat(32);
    let unknown = owner
        .start_change(request(&source, &first, &stamp, &other), limits())
        .await
        .unwrap_err();
    assert!(unknown.to_string().contains("holds no task"), "{unknown}");
    for (source, expected) in [
        (
            ChangeSource::Git {
                registry_id: entry(),
                location_id: "y".repeat(32),
            },
            "is no longer registered",
        ),
        (
            ChangeSource::Git {
                registry_id: "n".repeat(32),
                location_id: LOCATION.into(),
            },
            "is no longer registered",
        ),
        (
            ChangeSource::Native {
                checkout_id: "gone".into(),
            },
            "is no longer registered",
        ),
    ] {
        let refused = owner
            .start_change(request(&source, &first, &stamp, &task()), limits())
            .await
            .unwrap_err();
        assert!(refused.to_string().contains(expected), "{refused}");
    }
    assert_eq!(snapshot(&mut owner).await, before);
}

/// The full proof, and the checks of each write, refuse each changed row of a change, its
/// link or its current change.
#[tokio::test]
async fn the_proof_refuses_each_changed_row() {
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let cases = [
        ("the declaration heads", "UPDATE g_change SET declaration_heads='[]'".to_owned(), true),
        ("no change row", "DELETE FROM g_change_issue;DELETE FROM g_current_change;DELETE FROM g_change".to_owned(), false),
        ("a second change row", format!("INSERT INTO g_change SELECT scope_key,'{}',ticket_uuid,declaration_heads FROM g_change", "o".repeat(32)), false),
        ("an inactive link", "UPDATE g_change_issue SET active=0".to_owned(), true),
        ("a link of another role", "UPDATE g_change_issue SET role='closes'".to_owned(), true),
        ("a link to another task", format!("UPDATE g_change_issue SET issue_key='{}'", "u".repeat(32)), false),
        ("a link to the project", format!("UPDATE g_change_issue SET issue_ticket='{PROJECT_K}'"), true),
        ("no link row", "DELETE FROM g_change_issue".to_owned(), false),
        ("a change on a task ticket", format!("UPDATE g_change SET ticket_uuid='{TASK_K}'"), true),
        ("a current change of no change", format!("UPDATE g_current_change SET change_key='{}'", "o".repeat(32)), true),
        ("a current change of another ticket", format!("UPDATE g_current_change SET change_ticket='{TASK_K}'"), true),
        ("a current change of another owner", "UPDATE g_current_change SET owner_id='other'".to_owned(), true),
        ("a current change of no location", format!("UPDATE g_current_change SET location_id='{}'", "y".repeat(32)), true),
        ("a current change of a gone checkout", "UPDATE g_current_change SET location_id='checkout:gone'".to_owned(), true),
        ("a public declaration", "DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid=(SELECT carrier_hash FROM g_change_record WHERE record_kind='logical_change'))".to_owned(), true),
    ];
    for (case, sql, write_refuses) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        let source = git();
        let stamp = json!("2026-11-18T12:00:10Z");
        let task = task();
        owner
            .start_change(request(&source, &first, &stamp, &task), limits())
            .await
            .unwrap();
        if !tamper(&mut owner, &sql).await {
            println!("{case}: the schema refuses it");
            continue;
        }
        let refused = owner.verify(limits().admission).await;
        assert!(refused.is_err(), "{case}: the proof admits it");
        if write_refuses {
            // Fresh keys, so that no refusal of a duplicate key can stand in for the
            // refusal of the changed row.
            let fresh = keys("p", "00000000000000000000000000000000000000c2");
            let again = owner
                .start_change(request(&source, &fresh, &stamp, &task), limits())
                .await;
            assert!(again.is_err(), "{case}: a write admits it");
        }
    }
}

/// A current change of a Git location must name a change of that Git source.
#[tokio::test]
async fn a_current_change_must_name_a_change_of_its_source() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let stamp = json!("2026-11-18T12:00:10Z");
    let source = git();
    owner
        .start_change(request(&source, &first, &stamp, &task()), limits())
        .await
        .unwrap();
    let mut tx = owner.store.begin_write().await.unwrap();
    let mut budget = Budget::new(limits().admission.content).unwrap();
    let changes = BTreeMap::from([(
        first.0.clone(),
        (
            first.1.clone(),
            crate::change_record::Source {
                backend: Backend::Native,
                repository_id: HOST.into(),
            },
        ),
    )]);
    let refused = tx
        .admit_current_changes(&owner.principal, &changes, 1 << 16, &mut budget)
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("whose source is not the source"),
        "{refused}"
    );
    tx.rollback().await.unwrap();
}

/// Give fresh ledgers of one call.
fn ledgers() -> (Budget, ParseWork, SqlWork) {
    (
        Budget::new(limits().admission.content).unwrap(),
        ParseWork::new(limits().admission.parser).unwrap(),
        SqlWork {
            rows: 100_000,
            bytes: 64 << 20,
        },
    )
}

/// Read one text value through the owner's own connection.
async fn one_text(owner: &mut LocalOwnerRepository, sql: &str) -> String {
    let mut tx = owner.store.begin_write().await.unwrap();
    let rows = tx.query(sql).await.unwrap();
    tx.rollback().await.unwrap();
    rows[0][0].as_text().unwrap().clone()
}

/// The read of a change refuses an unknown key, and a change row whose declaration heads
/// are no JSON, name a record that is no declaration of the change, or name no record.
#[tokio::test]
async fn the_read_refuses_a_change_row_that_names_no_declaration() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let stamp = json!("2026-11-18T12:00:10Z");
    let source = git();
    owner
        .start_change(request(&source, &first, &stamp, &task()), limits())
        .await
        .unwrap();
    let link = one_text(&mut owner, "SELECT payload_hash FROM g_change_issue").await;
    let creation = one_text(
        &mut owner,
        &format!("SELECT b.uuid FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname='tkt-{TASK_K}' ORDER BY b.rid LIMIT 1"),
    )
    .await;
    let (mut budget, _, _) = ledgers();
    let mut tx = owner.store.begin_write().await.unwrap();
    let unknown = tx
        .change_entry(&owner.principal, &"o".repeat(32), &mut budget)
        .await
        .unwrap_err();
    assert!(
        unknown.to_string().contains("no change has the key"),
        "{unknown}"
    );
    for (heads, expected) in [
        ("x".to_owned(), "declaration heads of a change"),
        (
            json!([link]).to_string(),
            "is no logical change of it with a source",
        ),
        (json!([creation]).to_string(), "is not a valid record"),
    ] {
        tx.execute_bound(
            "UPDATE g_change SET declaration_heads=?1",
            vec![Value::Text(heads.clone())],
        )
        .await
        .unwrap();
        let refused = tx
            .change_entry(&owner.principal, &first.0, &mut budget)
            .await
            .unwrap_err();
        assert!(refused.to_string().contains(expected), "{heads}: {refused}");
    }
    tx.rollback().await.unwrap();
}

/// The proof refuses a current change of another owner, and one that names no change.
#[tokio::test]
async fn a_current_change_must_be_of_the_owner_and_of_a_change() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let stamp = json!("2026-11-18T12:00:10Z");
    let source = git();
    owner
        .start_change(request(&source, &first, &stamp, &task()), limits())
        .await
        .unwrap();
    let (mut budget, _, _) = ledgers();
    let changes = BTreeMap::from([(
        first.0.clone(),
        (
            first.1.clone(),
            crate::change_record::Source {
                backend: Backend::Git,
                repository_id: entry(),
            },
        ),
    )]);
    let mut tx = owner.store.begin_write().await.unwrap();
    tx.admit_current_changes(&owner.principal, &changes, 1 << 16, &mut budget)
        .await
        .unwrap();
    let none = tx
        .admit_current_changes(&owner.principal, &BTreeMap::new(), 1 << 16, &mut budget)
        .await
        .unwrap_err();
    assert!(
        none.to_string()
            .contains("names no change of this repository"),
        "{none}"
    );
    // Stock SQLite writes with no check of the foreign keys.
    tx.execute("PRAGMA defer_foreign_keys=ON").await.unwrap();
    tx.execute("UPDATE g_current_change SET owner_id='other'")
        .await
        .unwrap();
    let other = tx
        .admit_current_changes(&owner.principal, &changes, 1 << 16, &mut budget)
        .await
        .unwrap_err();
    assert!(
        other.to_string().contains("belongs to another owner"),
        "{other}"
    );
    tx.rollback().await.unwrap();
}

/// The writer of a change refuses a ticket that is no task, a stamp that is no date, an
/// empty user and a relation ID that a link holds, and writes nothing.
#[tokio::test]
async fn the_writer_refuses_each_bad_request() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let stamp = json!("2026-11-18T12:00:10Z");
    let source = git();
    let task = task();
    owner
        .start_change(request(&source, &first, &stamp, &task), limits())
        .await
        .unwrap();
    let before = snapshot(&mut owner).await;
    let second = keys("p", "00000000000000000000000000000000000000c2");
    let reused = (second.0.clone(), second.1.clone(), first.2.clone());
    let bad_ticket = (second.0.clone(), "ZZ".to_owned(), second.2.clone());
    let bad_stamp = json!("yesterday");
    let cases: [(ChangeStart<'_>, &str, &str); 5] = [
        (
            request(&source, &second, &stamp, &task),
            PROJECT_K,
            "is no task",
        ),
        (
            request(&source, &second, &bad_stamp, &task),
            TASK_K,
            "created_at",
        ),
        (
            ChangeStart {
                user: "",
                ..request(&source, &second, &stamp, &task)
            },
            TASK_K,
            "user is empty",
        ),
        (
            request(&source, &bad_ticket, &stamp, &task),
            TASK_K,
            "invalid native ticket identity",
        ),
        (
            request(&source, &reused, &stamp, &task),
            TASK_K,
            "names another link",
        ),
    ];
    for (mut late, ticket, expected) in cases {
        late.date = date(20);
        let (mut budget, mut parse, mut sql) = ledgers();
        let mut tx = owner.store.begin_write().await.unwrap();
        let refused = tx
            .write_change(
                &owner.principal,
                &late,
                ticket,
                limits(),
                (&mut budget, &mut parse, &mut sql),
            )
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
        tx.rollback().await.unwrap();
    }
    assert_eq!(snapshot(&mut owner).await, before);
}

/// The read of a task refuses two tickets of one Gest ID.
#[tokio::test]
async fn two_tickets_of_one_task_are_refused() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let other = "00000000000000000000000000000000000000c9";
    assert!(
        tamper(
            &mut owner,
            &format!("INSERT INTO ticket(tkt_uuid,gest_id,gossil_kind) SELECT '{other}',gest_id,gossil_kind FROM ticket WHERE tkt_uuid='{TASK_K}'"),
        )
        .await
    );
    let (mut budget, _, _) = ledgers();
    let mut tx = owner.store.begin_write().await.unwrap();
    let refused = task_ticket(&mut tx, &task(), &mut budget)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("two tickets hold"),
        "{refused}"
    );
    tx.rollback().await.unwrap();
}

/// The full proof refuses two links that share a relation ID, which the writer refuses.
#[tokio::test]
async fn the_proof_refuses_two_links_with_one_relation_id() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let stamp = json!("2026-11-18T12:00:10Z");
    let source = git();
    let task = task();
    owner
        .start_change(request(&source, &first, &stamp, &task), limits())
        .await
        .unwrap();
    let moved = "s".repeat(32);
    assert!(
        tamper(
            &mut owner,
            &format!("UPDATE g_change_issue SET relation_id='{moved}'")
        )
        .await
    );
    let second = keys("p", "00000000000000000000000000000000000000c2");
    let reused = (second.0.clone(), second.1.clone(), first.2.clone());
    let mut late = request(&source, &reused, &stamp, &task);
    late.date = date(20);
    let (mut budget, mut parse, mut sql) = ledgers();
    let mut tx = owner.store.begin_write().await.unwrap();
    tx.write_change(
        &owner.principal,
        &late,
        TASK_K,
        limits(),
        (&mut budget, &mut parse, &mut sql),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(
        tamper(
            &mut owner,
            &format!(
                "UPDATE g_change_issue SET relation_id='{}' WHERE relation_id='{moved}'",
                first.2
            ),
        )
        .await
    );
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused.to_string().contains("share the relation ID"),
        "{refused}"
    );
}
