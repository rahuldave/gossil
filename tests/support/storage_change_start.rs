//! Hold the unit controls of `start_change` and `find_changes`. They check the write of
//! the implicit change of a task, its reuse, the refusal of two live changes, and the
//! refusal by the full proof and by each write of each changed row of a change. They also
//! check `new_change`, `describe_change` and `done_change`, and the rules of a done mark.
use super::*;
use crate::storage::{
    ChangeDescribe, ChangeFinish, ChangeFinished, ChangeNew, InitializeOptions, Limits,
    PrivateIssueRequest, PrivateRecordWrite, SourceLocation,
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
        title: "Fix the parser".into(),
        body: String::new(),
        tasks: vec![task.clone()],
        done: None,
        versions: Vec::new(),
        points: Vec::new(),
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

/// Give a request to bind a fixture commit to a change, with no working copy.
/// # Arguments
/// * `change` - The key of the change.
/// * `oid` - The ID of the commit.
/// * `parents` - The IDs of its parents.
/// * `relation` - The relation ID of a new point.
/// # Returns
/// The request, dated 20 seconds after noon.
fn bind<'a>(
    change: &'a str,
    registry: &'a str,
    oid: &'a str,
    parents: &'a [String],
    relation: &'a str,
) -> crate::storage::ChangeBind<'a> {
    crate::storage::ChangeBind {
        change,
        registry_id: registry,
        algorithm: crate::change_record::CommitAlgorithm::Sha1,
        oid,
        parents,
        working_copy: None,
        current: None,
        live: false,
        relation,
        date: date(20),
        user: "agent",
    }
}

/// Make the fixture repository with one started change.
/// # Returns
/// The owner and the key of the change.
async fn started(path: &std::path::Path) -> (LocalOwnerRepository, String) {
    let mut owner = repository(path).await;
    let first = keys("q", "00000000000000000000000000000000000000c1");
    let stamp = json!("2026-11-18T12:00:10Z");
    owner
        .start_change(request(&git(), &first, &stamp, &task()), limits())
        .await
        .unwrap();
    (owner, first.0)
}

/// Bind writes the version and the point, which the full proof admits. A second bind of the
/// same commit writes nothing and gives the same point, and show reads both.
#[tokio::test]
async fn bind_writes_a_version_and_a_point_then_finds_them() {
    use crate::storage::PointMember;
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let oid = "a".repeat(40);
    let parents = ["b".repeat(40), "c".repeat(40)];
    let entry = entry();
    let bound = owner
        .bind_change(
            bind(&change, &entry, &oid, &parents, &"s".repeat(32)),
            limits(),
        )
        .await
        .unwrap();
    assert!(bound.written);
    assert_eq!(bound.change, change);
    assert_eq!(
        bound.point.members,
        vec![
            PointMember::Version {
                backend: "git".into(),
                oid: oid.clone()
            },
            PointMember::State { task: task() }
        ]
    );
    assert_eq!(
        bound.point.address,
        format!("point:{}", &bound.point.payload[..10])
    );
    owner.verify(limits().admission).await.unwrap();
    let after = snapshot(&mut owner).await;
    let again = owner
        .bind_change(
            bind(&change, &entry, &oid, &parents, &"o".repeat(32)),
            limits(),
        )
        .await
        .unwrap();
    assert!(!again.written);
    assert_eq!(again.point, bound.point);
    assert_eq!(snapshot(&mut owner).await, after);
    // A root commit, with no parent, is a second version with its own point.
    let root = "d".repeat(40);
    let second = owner
        .bind_change(bind(&change, &entry, &root, &[], &"o".repeat(32)), limits())
        .await
        .unwrap();
    assert!(second.written);
    owner.verify(limits().admission).await.unwrap();
    let found = owner
        .find_changes(ChangeQuery::Key(&change), limits().admission)
        .await
        .unwrap();
    // Each version records the parents that Git gives, in order, and a root commit none.
    for (commit, expected) in [(&oid, &parents[..]), (&root, &[][..])] {
        let payload = one_text(
            &mut owner,
            &format!("SELECT payload_hash FROM g_change_commit WHERE oid='{commit}'"),
        )
        .await;
        let (mut budget, _, _) = ledgers();
        let mut tx = owner.store.begin_write().await.unwrap();
        let (_, _, bytes) = tx
            .recorded_content(&owner.principal, &payload, &mut budget)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        let crate::change_record::ReadOutcome::Valid(record) = crate::change_record::read_with(
            &bytes,
            &mut crate::change_record::Allowance::default(),
        ) else {
            panic!("the payload {payload} is no valid record")
        };
        let Record::ChangeVersion(version) = *record else {
            panic!("the payload {payload} is no version")
        };
        assert_eq!(version.commit.oid, *commit);
        assert_eq!(version.commit.source_repository.repository_id, entry);
        assert_eq!(version.actual_parents.len(), expected.len());
        for (parent, wanted) in version.actual_parents.iter().zip(expected) {
            assert_eq!(parent.oid, *wanted);
            assert_eq!(
                parent.algorithm,
                crate::change_record::CommitAlgorithm::Sha1
            );
            assert_eq!(parent.source_repository.repository_id, entry);
        }
    }
    assert_eq!(found[0].versions, vec![oid, root]);
    assert_eq!(found[0].points, vec![bound.point, second.point]);
    let current = owner
        .find_changes(ChangeQuery::Current(&git()), limits().admission)
        .await
        .unwrap();
    assert_eq!(current, found);
}

/// Bind refuses a change that the repository lacks, a change of another source, a commit
/// of another object format, an ID that is not hex and a working copy that is not
/// registered, and writes nothing.
#[tokio::test]
async fn bind_refuses_each_bad_request() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let before = snapshot(&mut owner).await;
    let (entry, other, relation) = (entry(), "n".repeat(32), "s".repeat(32));
    let (oid, long, bad) = ("a".repeat(40), "a".repeat(64), "zz".to_owned());
    let unknown = "o".repeat(32);
    let working = crate::storage::BoundWorkingCopy {
        checkout_id: "gone".into(),
        root: "/gone".into(),
        device: "1".into(),
        inode: "2".into(),
    };
    let mut sha256 = bind(&change, &entry, &long, &[], &relation);
    sha256.algorithm = crate::change_record::CommitAlgorithm::Sha256;
    let mut unregistered = bind(&change, &entry, &oid, &[], &relation);
    unregistered.working_copy = Some(&working);
    let link = one_text(&mut owner, "SELECT relation_id FROM g_change_issue").await;
    let cases = [
        (
            bind(&unknown, &entry, &oid, &[], &relation),
            "no change has the key",
        ),
        (
            bind(&change, &other, &oid, &[], &relation),
            "is not the Git entry",
        ),
        (sha256, "another source or object format"),
        (
            bind(&change, &entry, &bad, &[], &relation),
            "the version of the commit zz",
        ),
        (unregistered, "is no longer registered as the checkout gone"),
        (
            bind(&change, &entry, &oid, &[], &link),
            "names another record",
        ),
    ];
    for (request, expected) in cases {
        let refused = owner.bind_change(request, limits()).await.unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
    }
    assert_eq!(snapshot(&mut owner).await, before);
}

/// The full proof refuses each changed row of a version or a point, and the checks of each
/// write refuse each row that names nothing.
#[tokio::test]
async fn the_proof_refuses_each_changed_bind_row() {
    let other = "o".repeat(32);
    let cases = [
        ("another commit", "UPDATE g_change_commit SET oid='e'||substr(oid,2)".to_owned(), false),
        ("a native commit", "UPDATE g_change_commit SET backend='native'".to_owned(), true),
        ("a commit of no change", format!("UPDATE g_change_commit SET change_key='{other}'"), true),
        ("a commit of no version", "UPDATE g_change_commit SET payload_hash='e'||substr(payload_hash,2)".to_owned(), true),
        ("no commit row", "DELETE FROM g_change_commit".to_owned(), false),
        ("an inactive point", "UPDATE g_change_point SET active=0".to_owned(), true),
        ("a member of another kind", "UPDATE g_change_point SET member_kind='other' WHERE member_kind='state'".to_owned(), true),
        ("a member of another task", format!("UPDATE g_change_point SET member_ref='{other}' WHERE member_kind='state'"), false),
        ("a point of no change", format!("UPDATE g_change_point SET change_key='{other}'"), true),
        ("a shared point", "UPDATE g_change_point SET scope_key='shared'".to_owned(), true),
        ("no point row", "DELETE FROM g_change_point".to_owned(), false),
        ("a public point", "DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid=(SELECT carrier_hash FROM g_change_record WHERE record_kind='change_point'))".to_owned(), true),
    ];
    for (case, sql, write_refuses) in cases {
        let temp = tempfile::tempdir().unwrap();
        let (mut owner, change) = started(&temp.path().join("repo")).await;
        let entry = entry();
        owner
            .bind_change(
                bind(&change, &entry, &"a".repeat(40), &[], &"s".repeat(32)),
                limits(),
            )
            .await
            .unwrap();
        if !tamper(&mut owner, &sql).await {
            println!("{case}: the schema refuses it");
            continue;
        }
        let refused = owner.verify(limits().admission).await;
        assert!(refused.is_err(), "{case}: the proof admits it");
        let again = owner
            .bind_change(
                bind(&change, &entry, &"f".repeat(40), &[], &"p".repeat(32)),
                limits(),
            )
            .await;
        assert_eq!(again.is_err(), write_refuses, "{case}: {again:?}");
    }
}

/// The full proof refuses a point that shares the relation ID of a link, which the writer
/// refuses.
#[tokio::test]
async fn the_proof_refuses_a_point_with_the_relation_id_of_a_link() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let link = one_text(&mut owner, "SELECT relation_id FROM g_change_issue").await;
    let moved = "s".repeat(32);
    assert!(
        tamper(
            &mut owner,
            &format!("UPDATE g_change_issue SET relation_id='{moved}'")
        )
        .await
    );
    owner
        .bind_change(
            bind(&change, &entry(), &"a".repeat(40), &[], &link),
            limits(),
        )
        .await
        .unwrap();
    assert!(
        tamper(
            &mut owner,
            &format!("UPDATE g_change_issue SET relation_id='{link}'")
        )
        .await
    );
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused.to_string().contains("share the relation ID"),
        "{refused}"
    );
}

/// Bind refuses a change row whose declaration heads are no JSON or name no one
/// declaration, and an attachment on the change that is no carrier.
#[tokio::test]
async fn bind_refuses_a_change_that_its_rows_do_not_prove() {
    for (sql, expected) in [
        (
            "UPDATE g_change SET declaration_heads='x'",
            "declaration heads of a change",
        ),
        (
            "UPDATE g_change SET declaration_heads='[]'",
            "has no one declaration with a source",
        ),
        (
            "UPDATE g_change SET declaration_heads=(SELECT json_array(payload_hash) FROM g_change_record WHERE record_kind='issue_change_link')",
            "has no one declaration with a source",
        ),
        (
            "INSERT INTO attachment(attachid,mtime,src,target,filename,comment,user) SELECT b.rid,9e6,'x',c.ticket_uuid,'f','','agent' FROM blob b, g_change c WHERE b.uuid=(SELECT payload_hash FROM g_change_record WHERE record_kind='logical_change')",
            "is not the carrier of a Gossil record",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let (mut owner, change) = started(&temp.path().join("repo")).await;
        assert!(tamper(&mut owner, sql).await, "{sql}");
        let refused = owner
            .bind_change(
                bind(&change, &entry(), &"a".repeat(40), &[], &"s".repeat(32)),
                limits(),
            )
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
    }
}

/// The record store refuses a version or a point on a K that is no change, and a point that
/// names a version that the change does not hold.
#[tokio::test]
async fn the_store_refuses_a_version_or_a_point_of_no_change() {
    use crate::change_record::{ChangePoint, Member, RecordRef};
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let ticket = one_text(&mut owner, "SELECT ticket_uuid FROM g_change").await;
    let point = |ticket: &str| {
        Record::ChangePoint(ChangePoint {
            change_id: EntityId {
                key: change.clone(),
                repository_id: HOST.into(),
                ticket_uuid: ticket.into(),
            },
            relation_id: "s".repeat(32),
            members: vec![Member::Version(RecordRef {
                carrier: "1".repeat(64),
                payload: "2".repeat(64),
            })],
            active: true,
            supersedes: Vec::new(),
        })
    };
    let mut unknown = point(&ticket);
    if let Record::ChangePoint(point) = &mut unknown {
        point.members.push(Member::Checkin {
            compartment: "m".repeat(32),
            checkin: "c".repeat(64),
        });
    }
    // A state that names the task with the K of its project is no state of the task.
    let mut misnamed = point(&ticket);
    if let Record::ChangePoint(point) = &mut misnamed {
        point.members.push(Member::State {
            project: "k".repeat(32),
            state: crate::change_record::EntityState {
                repository_id: HOST.into(),
                key: task(),
                ticket_uuid: PROJECT_K.into(),
                alias_groups: vec![vec!["d".repeat(64)]],
                contributor_ids: vec!["d".repeat(64)],
                scope: crate::change_record::Scope::Combined,
            },
        });
    }
    for (record, expected) in [
        (
            unknown,
            "which is no version of the change stored before it",
        ),
        (
            misnamed,
            "which is no version of the change stored before it",
        ),
        (point(TASK_K), "is neither"),
        (
            point(&ticket),
            "which is no version of the change stored before it",
        ),
    ] {
        let (mut budget, mut parse, mut sql) = ledgers();
        let mut tx = owner.store.begin_write().await.unwrap();
        let refused = tx
            .store_private_records(
                &owner.principal,
                &PrivateRecordWrite {
                    entities: &[],
                    records: &[record],
                    date: date(20),
                    user: "agent",
                    locations: &[],
                    defaults: &[],
                },
                limits().admission,
                &mut budget,
                &mut parse,
                &mut sql,
            )
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
        tx.rollback().await.unwrap();
    }
}

/// The rules of a version refuse each fault that the writer never writes.
#[test]
fn the_rules_of_a_version_refuse_each_fault() {
    use super::super::change_store::{TicketFacts, check_version};
    use crate::change_record::{
        ChangeVersion, CommitAlgorithm, CommitRef, ObjectFormat, RecordRef, Source,
    };
    let key = "q".repeat(32);
    let ticket = TicketFacts {
        key: &key,
        ticket: "00000000000000000000000000000000000000c1",
        host: HOST,
        artifacts: &[],
        before: None,
    };
    let source = Source {
        backend: Backend::Git,
        repository_id: entry(),
    };
    let commit = |algorithm, oid: &str| CommitRef {
        algorithm,
        oid: oid.into(),
        source_repository: source.clone(),
    };
    let good = ChangeVersion {
        change_id: EntityId {
            key: key.clone(),
            repository_id: HOST.into(),
            ticket_uuid: ticket.ticket.into(),
        },
        resolution: None,
        commit: commit(CommitAlgorithm::Sha256, &"a".repeat(64)),
        actual_parents: vec![commit(CommitAlgorithm::Sha256, &"b".repeat(64))],
        supersedes: Vec::new(),
    };
    let formats = BTreeMap::from([(entry(), ObjectFormat::Sha256)]);
    check_version(&good, &ticket, Some(&source), &formats, None).unwrap();
    let reference = RecordRef {
        carrier: "1".repeat(64),
        payload: "2".repeat(64),
    };
    let native = Source {
        backend: Backend::Native,
        repository_id: entry(),
    };
    let mut other_id = good.clone();
    other_id.change_id.key = "p".repeat(32);
    let mut resolved = good.clone();
    resolved.resolution = Some(reference.clone());
    let mut replaces = good.clone();
    replaces.supersedes = vec![reference];
    let mut parent = good.clone();
    parent.actual_parents = vec![commit(CommitAlgorithm::Sha1, &"b".repeat(40))];
    for (version, source, expected) in [
        (&other_id, Some(&source), "names another entity"),
        (&good, None, "comes before the declaration"),
        (&resolved, Some(&source), "has a resolution"),
        (&replaces, Some(&source), "has a resolution"),
        (&good, Some(&native), "another source than its change"),
        (&parent, Some(&source), "another source or object format"),
    ] {
        let refused = check_version(version, &ticket, source, &formats, None).unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
    }
    let mut undeclared = good.clone();
    undeclared.commit.source_repository.repository_id = "z".repeat(32);
    let elsewhere = Source {
        backend: Backend::Git,
        repository_id: "z".repeat(32),
    };
    let refused = check_version(&undeclared, &ticket, Some(&elsewhere), &formats, None)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("no declared Git entry"), "{refused}");
}

/// The rules of a native version admit a check-in of the code with its one parent, stored
/// before the version, and refuse each other check-in.
#[test]
fn the_rules_of_a_native_version_refuse_each_fault() {
    use super::super::change_store::{NativeCommit, TicketFacts, check_version};
    use crate::change_record::{ChangeVersion, CommitAlgorithm, CommitRef, Source};
    let key = "q".repeat(32);
    let ticket = TicketFacts {
        key: &key,
        ticket: "00000000000000000000000000000000000000c1",
        host: HOST,
        artifacts: &[],
        before: Some(100),
    };
    let native = Source {
        backend: Backend::Native,
        repository_id: HOST.into(),
    };
    let commit = |source: &Source, oid: &str| CommitRef {
        algorithm: if oid.len() == 40 {
            CommitAlgorithm::Sha1
        } else {
            CommitAlgorithm::Sha3_256
        },
        oid: oid.into(),
        source_repository: source.clone(),
    };
    let good = ChangeVersion {
        change_id: EntityId {
            key: key.clone(),
            repository_id: HOST.into(),
            ticket_uuid: ticket.ticket.into(),
        },
        resolution: None,
        commit: commit(&native, &"a".repeat(64)),
        actual_parents: vec![commit(&native, &"b".repeat(64))],
        supersedes: Vec::new(),
    };
    let facts = NativeCommit {
        rid: 50,
        branch: Some("trunk".into()),
        parents: vec!["b".repeat(64)],
    };
    let formats = BTreeMap::new();
    check_version(&good, &ticket, Some(&native), &formats, Some(&facts)).unwrap();
    let git = Source {
        backend: Backend::Git,
        repository_id: entry(),
    };
    let mut foreign = good.clone();
    foreign.actual_parents = vec![commit(&git, &"b".repeat(64))];
    let mut other_host = good.clone();
    other_host.commit.source_repository.repository_id = "z".repeat(32);
    let late = NativeCommit {
        rid: 100,
        ..facts.clone()
    };
    let compartment = NativeCommit {
        branch: Some("gossil-compartment/abc".into()),
        ..facts.clone()
    };
    let merge = NativeCommit {
        parents: vec!["b".repeat(64), "c".repeat(64)],
        ..facts.clone()
    };
    let mut orphan = good.clone();
    orphan.actual_parents.clear();
    for (version, held, expected) in [
        (&foreign, Some(&facts), "another source than its change"),
        (&other_host, Some(&facts), "another source than its change"),
        (&good, None, "no check-in stored before the version"),
        (&good, Some(&late), "no check-in stored before the version"),
        (&good, Some(&compartment), "a check-in C of a compartment"),
        (&good, Some(&merge), "more than one parent"),
        (&orphan, Some(&facts), "with the actual parents []"),
    ] {
        let refused = check_version(version, &ticket, Some(&native), &formats, held)
            .unwrap_err()
            .to_string();
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
    // A version not yet stored has no carrier, so each stored check-in comes before it.
    let unstored = TicketFacts {
        before: None,
        ..ticket
    };
    check_version(&good, &unstored, Some(&native), &formats, Some(&late)).unwrap();
}

/// The rules of a point refuse each fault that the writer never writes.
#[test]
fn the_rules_of_a_point_refuse_each_fault() {
    use super::super::change_store::{
        CheckinFacts, PointFacts, TaskFacts, TicketFacts, check_point,
    };
    use crate::change_record::{ChangePoint, EntityState, Member, RecordRef, Scope};
    let key = "q".repeat(32);
    let ticket = TicketFacts {
        key: &key,
        ticket: "00000000000000000000000000000000000000c1",
        host: HOST,
        artifacts: &[],
        before: Some(100),
    };
    let compartment = "m".repeat(32);
    let project = "k".repeat(32);
    let version = RecordRef {
        carrier: "1".repeat(64),
        payload: "2".repeat(64),
    };
    let creation = "3".repeat(64);
    let state = EntityState {
        repository_id: HOST.into(),
        key: task(),
        ticket_uuid: TASK_K.into(),
        contributor_ids: vec![creation.clone()],
        alias_groups: vec![vec![creation.clone()]],
        scope: Scope::Combined,
    };
    let checkin = |hash: &str| Member::Checkin {
        compartment: compartment.clone(),
        checkin: hash.into(),
    };
    let good = ChangePoint {
        change_id: EntityId {
            key: key.clone(),
            repository_id: HOST.into(),
            ticket_uuid: ticket.ticket.into(),
        },
        relation_id: "s".repeat(32),
        members: vec![
            Member::Version(version.clone()),
            checkin(&"c".repeat(64)),
            Member::State {
                project: project.clone(),
                state: state.clone(),
            },
        ],
        active: true,
        supersedes: Vec::new(),
    };
    let branch = format!("gossil-compartment/{compartment}");
    let facts = |rid: i64, private: bool, branch: Option<String>| CheckinFacts {
        rid,
        private,
        branch,
    };
    let checkins = BTreeMap::from([
        ("c".repeat(64), Some(facts(50, true, Some(branch.clone())))),
        ("d".repeat(64), Some(facts(50, false, Some(branch.clone())))),
        ("e".repeat(64), Some(facts(50, true, Some("trunk".into())))),
        ("f".repeat(64), Some(facts(150, true, Some(branch.clone())))),
        ("a".repeat(64), Some(facts(60, true, Some(branch)))),
        ("b".repeat(64), Some(facts(60, false, None))),
        (
            "9".repeat(64),
            Some(facts(150, false, Some("trunk".into()))),
        ),
        ("0".repeat(64), None),
    ]);
    let natives = std::collections::BTreeSet::from([compartment.clone()]);
    let tasks = BTreeMap::from([(
        TASK_K.to_owned(),
        TaskFacts {
            key: task(),
            project: project.clone(),
            artifacts: vec![(10, creation.clone())],
        },
    )]);
    let versions = [version.clone()];
    let all = PointFacts {
        declared: true,
        versions: &versions,
        natives: &natives,
        checkins: &checkins,
        tasks: &tasks,
    };
    check_point(&good, &ticket, &all).unwrap();
    let with = |members: Vec<Member>| ChangePoint {
        members,
        ..good.clone()
    };
    let state_of = |project: &str, state: &EntityState| Member::State {
        project: project.into(),
        state: state.clone(),
    };
    // A point written by hand may name no version, two check-ins of one compartment, a
    // check-in of the code and no task (COMP-T01).
    let code = |hash: &str| Member::Checkin {
        compartment: HOST.into(),
        checkin: hash.into(),
    };
    for members in [
        vec![checkin(&"c".repeat(64)), checkin(&"a".repeat(64))],
        vec![code(&"e".repeat(64))],
        vec![state_of(&project, &state)],
        vec![code(&"b".repeat(64))],
    ] {
        check_point(&with(members.clone()), &ticket, &all)
            .unwrap_or_else(|why| panic!("{members:?}: {why}"));
    }
    let mut shared = state.clone();
    shared.scope = Scope::Shared;
    let mut unknown = state.clone();
    unknown.key = "u".repeat(32);
    let mut other_id = good.clone();
    other_id.change_id.repository_id = "f".repeat(40);
    let other_version = RecordRef {
        carrier: "4".repeat(64),
        payload: "5".repeat(64),
    };
    let foreign = Member::Checkin {
        compartment: "n".repeat(32),
        checkin: "c".repeat(64),
    };
    let base = |extra: Member| {
        with(vec![
            Member::Version(version.clone()),
            extra,
            state_of(&project, &state),
        ])
    };
    let cases = [
        (other_id, "names another entity"),
        (
            base(Member::Version(other_version)),
            "which is no version of the change",
        ),
        (base(foreign), "neither the code nor a declared native"),
        (
            base(checkin(&"d".repeat(64))),
            "no check-in of the compartment",
        ),
        (
            base(checkin(&"e".repeat(64))),
            "no check-in of the compartment",
        ),
        (
            base(checkin(&"f".repeat(64))),
            "no check-in of the compartment",
        ),
        (
            base(checkin(&"0".repeat(64))),
            "no check-in of the compartment",
        ),
        // A check-in of a compartment is no check-in of the code, and a code check-in must
        // be stored before the point.
        (
            base(code(&"c".repeat(64))),
            "no check-in of the compartment",
        ),
        (
            base(code(&"0".repeat(64))),
            "no check-in of the compartment",
        ),
        (
            base(code(&"9".repeat(64))),
            "no check-in of the compartment",
        ),
        (
            with(vec![
                Member::Version(version.clone()),
                state_of(&project, &unknown),
            ]),
            "which this repository does not hold",
        ),
        (
            with(vec![
                Member::Version(version.clone()),
                state_of(&"l".repeat(32), &state),
            ]),
            "which is not its project",
        ),
        (
            with(vec![
                Member::Version(version.clone()),
                state_of(&project, &shared),
            ]),
            "has the scope shared",
        ),
        (
            with(vec![state_of(&project, &state), {
                let mut again = state.clone();
                again.contributor_ids.push("6".repeat(64));
                state_of(&project, &again)
            }]),
            "twice",
        ),
    ];
    for (point, expected) in cases {
        let refused = check_point(&point, &ticket, &all).unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
    }
    let undeclared = PointFacts {
        declared: false,
        ..all
    };
    let refused = check_point(&good, &ticket, &undeclared).unwrap_err();
    assert!(
        refused.to_string().contains("comes before the declaration"),
        "{refused}"
    );
}

/// The rules of `active` and `supersedes` admit a new point and one withdrawal of each
/// head, and refuse each other successor (CHANGE-06, decision 11).
#[test]
fn the_rules_of_a_withdrawal_refuse_each_fault() {
    use super::super::change_store::{PointFamily, check_successor};
    use crate::change_record::{ChangePoint, Member, RecordRef};
    let k = "00000000000000000000000000000000000000c1";
    let key = "q".repeat(32);
    let member = Member::Checkin {
        compartment: HOST.into(),
        checkin: "c".repeat(64),
    };
    let first = RecordRef {
        carrier: "1".repeat(64),
        payload: "2".repeat(64),
    };
    let point = ChangePoint {
        change_id: EntityId {
            key: key.clone(),
            repository_id: HOST.into(),
            ticket_uuid: k.into(),
        },
        relation_id: "s".repeat(32),
        members: vec![member.clone()],
        active: true,
        supersedes: Vec::new(),
    };
    check_successor(&point, k, &key, None).unwrap();
    let family = PointFamily {
        change: k.into(),
        members: vec![member.clone()],
        heads: vec![(first.clone(), true)],
    };
    let withdrawal = ChangePoint {
        active: false,
        supersedes: vec![first.clone()],
        ..point.clone()
    };
    check_successor(&withdrawal, k, &key, Some(&family)).unwrap();
    let withdrawn = PointFamily {
        heads: vec![(
            RecordRef {
                carrier: "3".repeat(64),
                payload: "4".repeat(64),
            },
            false,
        )],
        ..family.clone()
    };
    let twice = ChangePoint {
        supersedes: vec![withdrawn.heads[0].0.clone()],
        ..withdrawal.clone()
    };
    let other_member = ChangePoint {
        members: vec![Member::Checkin {
            compartment: HOST.into(),
            checkin: "d".repeat(64),
        }],
        ..withdrawal.clone()
    };
    let mut other_carrier = withdrawal.clone();
    other_carrier.supersedes[0].carrier = "9".repeat(64);
    let cases = [
        (&withdrawal, None, "replaces no stored point"),
        (
            &ChangePoint {
                active: false,
                ..point.clone()
            },
            None,
            "replaces no stored point",
        ),
        (&point, Some(&family), "which another record has"),
        (
            &ChangePoint {
                active: true,
                ..withdrawal.clone()
            },
            Some(&family),
            "this build writes only a withdrawal",
        ),
        (
            &other_member,
            Some(&family),
            "keeps the change and the members",
        ),
        (&withdrawal, Some(&withdrawn), "exactly the heads"),
        (&other_carrier, Some(&family), "exactly the heads"),
        (&twice, Some(&withdrawn), "withdrawn already"),
        (
            &ChangePoint {
                supersedes: vec![first.clone(), first.clone()],
                ..withdrawal.clone()
            },
            Some(&family),
            "exactly the heads",
        ),
    ];
    for (record, family, expected) in cases {
        let refused = check_successor(record, k, &key, family).unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
    }
    let refused =
        check_successor(&withdrawal, "f".repeat(40).as_str(), &key, Some(&family)).unwrap_err();
    assert!(refused.to_string().contains("another change"), "{refused}");
}

/// The address of a point takes 10 digits, and one more digit for each digit that it shares
/// with another point.
#[test]
fn an_address_grows_until_no_other_point_shares_it() {
    use super::super::change_bind::address;
    let one = format!("{}1{}", "a".repeat(11), "0".repeat(52));
    let two = format!("{}2{}", "a".repeat(11), "0".repeat(52));
    let other = "b".repeat(64);
    let all = [one.clone(), two.clone(), other.clone()];
    assert_eq!(
        address(&one, &all).unwrap(),
        format!("point:{}1", "a".repeat(11))
    );
    assert_eq!(
        address(&other, &all).unwrap(),
        format!("point:{}", "b".repeat(10))
    );
    // A hash that a hand edit left as other than lowercase hex is refused, not sliced.
    for bad in [
        String::new(),
        format!("{}é{}", "a".repeat(9), "0".repeat(53)),
        "z".repeat(64),
        "A".repeat(64),
    ] {
        let error = address(&bad, &all).unwrap_err();
        assert!(
            error.to_string().contains("is not lowercase hex"),
            "{error}"
        );
    }
}

/// Give a request to make a change with no task of the fixture Git source.
fn made<'a>(key: &'a str, ticket: &'a str, stamp: &'a serde_json::Value) -> ChangeNew<'a> {
    ChangeNew {
        source: Box::leak(Box::new(git())),
        key,
        ticket,
        title: "Tidy",
        body: "first",
        date: date(30),
        stamp,
        user: "agent",
    }
}

/// Give a request to mark a change done.
fn finish(change: &str) -> ChangeFinish<'_> {
    ChangeFinish {
        change,
        date: date(40),
        user: "agent",
    }
}

/// New makes a change with no task and makes it current, describe replaces its text and
/// writes nothing when the text stays, and done writes a final mark with an `implements`
/// link to the task of a change with a version. The full proof admits each write.
#[tokio::test]
async fn new_describe_and_done_write_what_the_proof_admits() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let entry = entry();
    let oid = "a".repeat(40);
    owner
        .bind_change(bind(&change, &entry, &oid, &[], &"s".repeat(32)), limits())
        .await
        .unwrap();
    let stamp = json!("2026-11-18T12:00:30Z");
    let fresh = "n".repeat(32);
    owner
        .new_change(
            made(&fresh, "00000000000000000000000000000000000000c2", &stamp),
            limits(),
        )
        .await
        .unwrap();
    owner.verify(limits().admission).await.unwrap();
    let found = owner
        .find_changes(ChangeQuery::Current(&git()), limits().admission)
        .await
        .unwrap();
    assert_eq!(found[0].key, fresh);
    assert_eq!(
        (found[0].title.as_str(), found[0].body.as_str()),
        ("Tidy", "first")
    );
    assert!(found[0].tasks.is_empty() && found[0].done.is_none());
    let describe = |title, body| ChangeDescribe {
        change: &change,
        title,
        body,
        date: date(35),
        user: "agent",
    };
    assert!(
        owner
            .describe_change(describe(Some("Parse"), Some("the plan")), limits())
            .await
            .unwrap()
    );
    let after = snapshot(&mut owner).await;
    assert!(
        !owner
            .describe_change(describe(Some("Parse"), None), limits())
            .await
            .unwrap()
    );
    assert_eq!(snapshot(&mut owner).await, after);
    owner.verify(limits().admission).await.unwrap();
    // The change of the task is current at no location now, so done clears none.
    let finished = owner.done_change(finish(&change), limits()).await.unwrap();
    assert_eq!(
        finished,
        ChangeFinished::Written {
            versions: 1,
            tasks: vec![task()],
            cleared: 0,
        }
    );
    owner.verify(limits().admission).await.unwrap();
    let after = snapshot(&mut owner).await;
    assert_eq!(
        owner.done_change(finish(&change), limits()).await.unwrap(),
        ChangeFinished::Already
    );
    assert_eq!(snapshot(&mut owner).await, after);
    let found = owner
        .find_changes(ChangeQuery::Key(&change), limits().admission)
        .await
        .unwrap();
    assert_eq!(found[0].done, Some(vec![oid]));
    assert_eq!(
        (found[0].title.as_str(), found[0].body.as_str()),
        ("Parse", "the plan")
    );
    // Done of the current change clears it.
    assert_eq!(
        owner.done_change(finish(&fresh), limits()).await.unwrap(),
        ChangeFinished::Written {
            versions: 0,
            tasks: Vec::new(),
            cleared: 1,
        }
    );
    assert!(
        owner
            .find_changes(ChangeQuery::Current(&git()), limits().admission)
            .await
            .unwrap()
            .is_empty()
    );
    owner.verify(limits().admission).await.unwrap();
}

/// New refuses a repository with no project or with two, and a location that is not
/// registered. Describe and done refuse a key that names no change. Each writes nothing.
#[tokio::test]
async fn new_describe_and_done_refuse_each_bad_request() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, _change) = started(&temp.path().join("repo")).await;
    let stamp = json!("2026-11-18T12:00:30Z");
    let ticket = "00000000000000000000000000000000000000c2";
    let fresh = "n".repeat(32);
    let before = snapshot(&mut owner).await;
    let lost = ChangeSource::Git {
        registry_id: entry(),
        location_id: "y".repeat(32),
    };
    let request = ChangeNew {
        source: &lost,
        ..made(&fresh, ticket, &stamp)
    };
    let refused = owner.new_change(request, limits()).await.unwrap_err();
    assert_eq!(snapshot(&mut owner).await, before, "{refused}");
    let unknown = "o".repeat(32);
    let refused = owner
        .describe_change(
            ChangeDescribe {
                change: &unknown,
                title: Some("x"),
                body: None,
                date: date(35),
                user: "agent",
            },
            limits(),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("no change has the key"),
        "{refused}"
    );
    let refused = owner
        .done_change(finish(&unknown), limits())
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("no change has the key"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    // With the one project archived, the repository has none.
    assert!(
        tamper(
            &mut owner,
            "UPDATE g_gest_projects SET archived_at='2026-11-18T12:00:00Z'"
        )
        .await
    );
    let tampered = snapshot(&mut owner).await;
    let refused = owner
        .new_change(made(&fresh, ticket, &stamp), limits())
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("no one project"), "{refused}");
    assert_eq!(snapshot(&mut owner).await, tampered);
}

/// The writer refuses a done mark with no `implements` link to the task of a change with
/// a version, and the shared rule refuses each mismatch of links and tasks.
#[tokio::test]
async fn a_done_mark_needs_an_implements_link_to_each_task() {
    use super::super::change_store::check_complete;
    use crate::change_record::{ChangeDone, RecordRef};
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let entry = entry();
    owner
        .bind_change(
            bind(&change, &entry, &"a".repeat(40), &[], &"s".repeat(32)),
            limits(),
        )
        .await
        .unwrap();
    let version = RecordRef {
        carrier: one_text(
            &mut owner,
            "SELECT carrier_hash FROM g_change_record WHERE record_kind='change_version'",
        )
        .await,
        payload: one_text(&mut owner, "SELECT payload_hash FROM g_change_commit").await,
    };
    let ticket = "00000000000000000000000000000000000000c1";
    let done = Record::ChangeDone(ChangeDone {
        change_id: EntityId {
            key: change.clone(),
            repository_id: HOST.into(),
            ticket_uuid: ticket.into(),
        },
        versions: vec![version.clone()],
    });
    let before = snapshot(&mut owner).await;
    let refused = owner
        .write_private_records(
            PrivateRecordWrite {
                entities: &[],
                records: &[done],
                date: date(40),
                user: "agent",
                locations: &[],
                defaults: &[],
            },
            limits(),
        )
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("does not have an implements link"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    let tasks = std::collections::BTreeSet::from([task()]);
    let none = std::collections::BTreeSet::new();
    let versions = [version];
    check_complete(&change, &versions, &tasks, &tasks).unwrap();
    check_complete(&change, &[], &tasks, &none).unwrap();
    for (finished, implemented) in [(&versions[..], &none), (&[][..], &tasks)] {
        let refused = check_complete(&change, finished, &tasks, implemented).unwrap_err();
        assert!(refused.to_string().contains(&change), "{refused}");
    }
}

/// The rules of a done mark and of an `implements` link refuse each fault that the writer
/// never writes.
#[test]
fn the_rules_of_a_done_mark_refuse_each_fault() {
    use super::super::change_store::{ImplementsFacts, TicketFacts, check_done, check_implements};
    use crate::change_record::{ChangeDone, EntityState, ImplementsLink, RecordRef, Scope};
    let key = "q".repeat(32);
    let ticket = TicketFacts {
        key: &key,
        ticket: "00000000000000000000000000000000000000c1",
        host: HOST,
        artifacts: &[],
        before: Some(100),
    };
    let version = RecordRef {
        carrier: "1".repeat(64),
        payload: "2".repeat(64),
    };
    let other = RecordRef {
        carrier: "3".repeat(64),
        payload: "2".repeat(64),
    };
    let id = EntityId {
        key: key.clone(),
        repository_id: HOST.into(),
        ticket_uuid: ticket.ticket.into(),
    };
    let done = ChangeDone {
        change_id: id.clone(),
        versions: vec![version.clone()],
    };
    let message = |result: Result<(), StorageError>| result.unwrap_err().to_string();
    check_done(&done, &ticket, true, std::slice::from_ref(&version), false).unwrap();
    for (declared, held, earlier, expected) in [
        (
            false,
            &[version.clone()][..],
            false,
            "comes before the declaration",
        ),
        (
            true,
            &[version.clone()][..],
            true,
            "follows another done mark",
        ),
        (
            true,
            &[other.clone()][..],
            false,
            "does not name exactly the versions",
        ),
        (true, &[][..], false, "does not name exactly the versions"),
    ] {
        let refused = message(check_done(&done, &ticket, declared, held, earlier));
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
    let mut moved = done.clone();
    moved.change_id.key = "p".repeat(32);
    let refused = message(check_done(
        &moved,
        &ticket,
        true,
        std::slice::from_ref(&version),
        false,
    ));
    assert!(refused.contains("names another entity"), "{refused}");
    let name = "4".repeat(64);
    let artifacts = [(5, name.clone())];
    let issue = EntityId {
        key: task(),
        repository_id: HOST.into(),
        ticket_uuid: TASK_K.into(),
    };
    let link = ImplementsLink {
        change_id: id,
        relation_id: "r".repeat(32),
        issue: issue.clone(),
        issue_state: EntityState {
            repository_id: HOST.into(),
            key: task(),
            ticket_uuid: TASK_K.into(),
            contributor_ids: vec![name.clone()],
            alias_groups: vec![vec![name.clone()]],
            scope: Scope::Combined,
        },
        versions: vec![version.clone()],
        active: true,
        supersedes: Vec::new(),
    };
    let linked = std::collections::BTreeSet::from([task()]);
    let none = std::collections::BTreeSet::new();
    let task_id = task();
    let finished = [version.clone()];
    let facts = |done, task, linked, implemented| ImplementsFacts {
        done,
        task,
        linked,
        implemented,
    };
    let good = Some((task_id.as_str(), &artifacts[..]));
    check_implements(
        &link,
        &ticket,
        &facts(Some(&finished[..]), good, &linked, &none),
    )
    .unwrap();
    let otherwise = [other];
    let inactive = ImplementsLink {
        active: false,
        ..link.clone()
    };
    let mut moved = link.clone();
    moved.change_id.key = "p".repeat(32);
    let mut stale = link.clone();
    stale.issue_state.contributor_ids = vec!["5".repeat(64)];
    stale.issue_state.alias_groups = vec![vec!["5".repeat(64)]];
    for (link, facts, expected) in [
        (
            &link,
            facts(None, good, &linked, &none),
            "comes before the done mark",
        ),
        (
            &link,
            facts(Some(&otherwise[..]), good, &linked, &none),
            "does not name exactly the versions",
        ),
        (
            &link,
            facts(Some(&finished[..]), None, &linked, &none),
            "which this repository does not hold",
        ),
        (
            &link,
            facts(Some(&finished[..]), good, &none, &none),
            "for which the change was not planned",
        ),
        (
            &link,
            facts(Some(&finished[..]), good, &linked, &linked),
            "which another implements link of the change names",
        ),
        (
            &inactive,
            facts(Some(&finished[..]), good, &linked, &none),
            "is withdrawn or replaces a link",
        ),
        (
            &moved,
            facts(Some(&finished[..]), good, &linked, &none),
            "names another entity",
        ),
        (
            &stale,
            facts(Some(&finished[..]), good, &linked, &none),
            "issue_state",
        ),
    ] {
        let refused = message(check_implements(link, &ticket, &facts));
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
}

/// The writer refuses an `implements` link with no done mark in the same write, and a link
/// to a task that the repository lacks, and writes nothing. A done mark whose stored
/// payload is no done mark is refused too.
#[tokio::test]
async fn the_writer_refuses_a_link_with_no_done_mark_or_task() {
    use crate::change_record::{ChangeDone, EntityState, ImplementsLink, RecordRef, Scope};
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    owner
        .bind_change(
            bind(&change, &entry(), &"a".repeat(40), &[], &"s".repeat(32)),
            limits(),
        )
        .await
        .unwrap();
    let version = RecordRef {
        carrier: one_text(
            &mut owner,
            "SELECT carrier_hash FROM g_change_record WHERE record_kind='change_version'",
        )
        .await,
        payload: one_text(&mut owner, "SELECT payload_hash FROM g_change_commit").await,
    };
    let creation = one_text(
        &mut owner,
        &format!("SELECT b.uuid FROM blob b JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='tkt-{TASK_K}'"),
    )
    .await;
    let id = EntityId {
        key: change.clone(),
        repository_id: HOST.into(),
        ticket_uuid: "00000000000000000000000000000000000000c1".into(),
    };
    let link = |ticket: &str| {
        Record::Implements(ImplementsLink {
            change_id: id.clone(),
            relation_id: "w".repeat(32),
            issue: EntityId {
                key: task(),
                repository_id: HOST.into(),
                ticket_uuid: ticket.into(),
            },
            issue_state: EntityState {
                repository_id: HOST.into(),
                key: task(),
                ticket_uuid: ticket.into(),
                contributor_ids: vec![creation.clone()],
                alias_groups: vec![vec![creation.clone()]],
                scope: Scope::Combined,
            },
            versions: vec![version.clone()],
            active: true,
            supersedes: Vec::new(),
        })
    };
    let done = Record::ChangeDone(ChangeDone {
        change_id: id.clone(),
        versions: vec![version.clone()],
    });
    let before = snapshot(&mut owner).await;
    for (records, expected) in [
        (vec![link(TASK_K)], "comes before the done mark"),
        (
            vec![done, link("00000000000000000000000000000000000000c9")],
            "which this repository does not hold",
        ),
    ] {
        let refused = owner
            .write_private_records(
                PrivateRecordWrite {
                    entities: &[],
                    records: &records,
                    date: date(40),
                    user: "agent",
                    locations: &[],
                    defaults: &[],
                },
                limits(),
            )
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
        assert_eq!(snapshot(&mut owner).await, before, "{expected}");
    }
}

/// The writer refuses, before any write, a description or a new change whose `ticket`,
/// `ticketchng` or `event` row is too large for one SQLite row, and the CLI maps the refusal
/// to status 64. SQLite would store such a value as NULL with no error. JSON escapes make the
/// rows larger than the text. Under the real ceiling the writer stores the same description,
/// and the proof admits it.
#[tokio::test]
async fn a_description_over_the_row_ceiling_is_refused_before_any_write() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let body = "\u{1}".repeat(4_000);
    let describe = ChangeDescribe {
        change: &change,
        title: None,
        body: Some(&body),
        date: date(35),
        user: "agent",
    };
    let before = snapshot(&mut owner).await;
    crate::storage::inject_row_ceiling(Some(20_000));
    let refused = owner.describe_change(describe, limits()).await.unwrap_err();
    crate::storage::inject_row_ceiling(None);
    assert!(crate::storage::row_too_large(&refused), "{refused}");
    assert!(
        refused
            .to_string()
            .contains(" bytes is more than the 20000 bytes of one row"),
        "{refused}"
    );
    assert_eq!(
        crate::product::issue::IssueFailure::from_error(&refused).status,
        64
    );
    assert_eq!(snapshot(&mut owner).await, before);
    // New stores a creation, which the same ceiling guards.
    let stamp = json!("2026-11-18T12:00:30Z");
    let fresh = "n".repeat(32);
    let large = ChangeNew {
        body: &body,
        ..made(&fresh, "00000000000000000000000000000000000000c2", &stamp)
    };
    crate::storage::inject_row_ceiling(Some(20_000));
    let refused = owner.new_change(large, limits()).await.unwrap_err();
    crate::storage::inject_row_ceiling(None);
    assert!(crate::storage::row_too_large(&refused), "{refused}");
    assert_eq!(snapshot(&mut owner).await, before);
    assert!(owner.describe_change(describe, limits()).await.unwrap());
    owner.new_change(large, limits()).await.unwrap();
    owner.verify(limits().admission).await.unwrap();
}

/// Done clears each current row of its change. The fixed-cost rule of each write and the
/// full proof refuse a current row that names a done change, so the hook never binds a
/// commit to a done change in silence.
#[tokio::test]
async fn a_current_row_of_a_done_change_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    assert_eq!(
        owner.done_change(finish(&change), limits()).await.unwrap(),
        ChangeFinished::Written {
            versions: 0,
            tasks: vec![],
            cleared: 1,
        }
    );
    owner.verify(limits().admission).await.unwrap();
    let sql = format!(
        "INSERT INTO g_current_change SELECT o.owner_id,l.location_id,c.change_key,c.ticket_uuid FROM g_local_owner o, g_source_location l, g_change c WHERE c.change_key='{change}'"
    );
    assert!(tamper(&mut owner, &sql).await);
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused.to_string().contains("g_current_change"),
        "{refused}"
    );
    let tampered = snapshot(&mut owner).await;
    let refused = owner
        .describe_change(
            ChangeDescribe {
                change: &change,
                title: Some("x"),
                body: None,
                date: date(35),
                user: "agent",
            },
            limits(),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("g_current_change"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, tampered);
}

/// A bind that took the current change of its location, or the live change of a task,
/// refuses and writes nothing when a `done` of that change ran between its read and its
/// write. A bind that names the change by its key binds the done change, as documented.
#[tokio::test]
async fn a_bind_of_the_current_change_refuses_after_a_done() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let entry = entry();
    let oid = "a".repeat(40);
    let relation = "s".repeat(32);
    owner.done_change(finish(&change), limits()).await.unwrap();
    let before = snapshot(&mut owner).await;
    let current = crate::storage::ChangeBind {
        current: Some(LOCATION),
        ..bind(&change, &entry, &oid, &[], &relation)
    };
    let refused = owner.bind_change(current, limits()).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("is no longer the current change"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    let live = crate::storage::ChangeBind {
        live: true,
        ..bind(&change, &entry, &oid, &[], &relation)
    };
    let refused = owner.bind_change(live, limits()).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("so its task no longer names it"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    let bound = owner
        .bind_change(bind(&change, &entry, &oid, &[], &relation), limits())
        .await
        .unwrap();
    assert!(bound.written);
    owner.verify(limits().admission).await.unwrap();
}

/// Show lists the versions of a done mark in the order of their binds, as it lists the
/// versions of the change, and not in the order of the commit IDs.
#[tokio::test]
async fn a_done_mark_lists_its_versions_in_the_order_of_the_binds() {
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let entry = entry();
    let (first, second) = ("b".repeat(40), "a".repeat(40));
    owner
        .bind_change(
            bind(&change, &entry, &first, &[], &"s".repeat(32)),
            limits(),
        )
        .await
        .unwrap();
    owner
        .bind_change(
            bind(
                &change,
                &entry,
                &second,
                std::slice::from_ref(&first),
                &"t".repeat(32),
            ),
            limits(),
        )
        .await
        .unwrap();
    owner.done_change(finish(&change), limits()).await.unwrap();
    let found = owner
        .find_changes(ChangeQuery::Key(&change), limits().admission)
        .await
        .unwrap();
    assert_eq!(found[0].versions, vec![first.clone(), second.clone()]);
    assert_eq!(found[0].done, Some(vec![first, second]));
}

/// The full proof compares the stored rows of a done mark and its `implements` links with
/// the replay, and refuses each changed row. A deleted done row would make the done change
/// live again.
#[tokio::test]
async fn the_proof_refuses_each_changed_done_row() {
    let other = "o".repeat(32);
    let cases = [
        ("no done row", "DELETE FROM g_change_done".to_owned()),
        (
            "no version",
            "UPDATE g_change_done SET versions='[]'".to_owned(),
        ),
        (
            "a shared done row",
            "UPDATE g_change_done SET scope_key='shared'".to_owned(),
        ),
        (
            "no implements row",
            "DELETE FROM g_change_issue WHERE role='implements'".to_owned(),
        ),
        (
            "another task",
            format!("UPDATE g_change_issue SET issue_key='{other}' WHERE role='implements'"),
        ),
        (
            "a shared implements row",
            "UPDATE g_change_issue SET scope_key='shared' WHERE role='implements'".to_owned(),
        ),
    ];
    for (case, sql) in cases {
        let temp = tempfile::tempdir().unwrap();
        let (mut owner, change) = started(&temp.path().join("repo")).await;
        owner
            .bind_change(
                bind(&change, &entry(), &"a".repeat(40), &[], &"s".repeat(32)),
                limits(),
            )
            .await
            .unwrap();
        owner.done_change(finish(&change), limits()).await.unwrap();
        owner.verify(limits().admission).await.unwrap();
        if !tamper(&mut owner, &sql).await {
            println!("{case}: the schema refuses it");
            continue;
        }
        let refused = owner.verify(limits().admission).await;
        assert!(refused.is_err(), "{case}: the proof admits it");
    }
}

/// `link` refuses a change that the repository lacks, a request with no member and a task
/// that the repository lacks, and writes nothing. A prefix of two versions, two check-ins
/// or two points is refused, and a member given twice counts once. The fixture writes one
/// more check-in event in a transaction that it rolls back.
#[tokio::test]
async fn link_and_unlink_refuse_each_bad_request() {
    use crate::storage::{ChangeLink, LinkCheckin};
    let temp = tempfile::tempdir().unwrap();
    let (mut owner, change) = started(&temp.path().join("repo")).await;
    let entry = entry();
    let (oid, root) = ("a".repeat(40), "d".repeat(40));
    for (commit, relation) in [(&oid, "s".repeat(32)), (&root, "o".repeat(32))] {
        owner
            .bind_change(bind(&change, &entry, commit, &[], &relation), limits())
            .await
            .unwrap();
    }
    let before = snapshot(&mut owner).await;
    let link =
        |change: &'static str, versions: &'static [String], tasks: &'static [String]| ChangeLink {
            change,
            checkins: &[],
            versions,
            tasks,
            relation: "r".repeat(32).leak(),
            date: date(30),
            user: "tester",
        };
    let change: &'static str = change.leak();
    let none: &'static [String] = Vec::new().leak();
    let unknown_task: &'static [String] = vec!["z".repeat(32)].leak();
    let cases = [
        (
            link(&*"o".repeat(32).leak(), none, unknown_task),
            "no change has the key",
        ),
        (
            link(change, none, none),
            "a point needs at least one member",
        ),
        (
            link(change, none, unknown_task),
            "this repository holds no task",
        ),
    ];
    for (request, expected) in cases {
        let refused = owner.link_change(request, limits()).await.unwrap_err();
        assert!(
            refused.to_string().contains(expected),
            "{expected}: {refused}"
        );
    }
    assert_eq!(snapshot(&mut owner).await, before);
    // A member given twice counts once, so the same members as the point of the first
    // bind write nothing.
    let twice: &'static [String] = vec![oid.clone(), oid[..7].to_owned()].leak();
    let tasks: &'static [String] = vec![task(), task()].leak();
    let again = owner
        .link_change(link(change, twice, tasks), limits())
        .await
        .unwrap();
    assert!(!again.written);
    assert_eq!(snapshot(&mut owner).await, before);
    // An empty prefix matches each version, each check-in and each point.
    let version = one_text(
        &mut owner,
        "SELECT payload_hash FROM g_change_commit LIMIT 1",
    )
    .await;
    let (mut budget, mut parse, _) = ledgers();
    let mut tx = owner.store.begin_write().await.unwrap();
    let k = "00000000000000000000000000000000000000c1";
    let refused = tx
        .link_version(change, k, "", &mut budget)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("names more than one version"),
        "{refused}"
    );
    // A payload of a version is no point.
    let refused =
        super::super::change_store::valid_point(&mut tx, &owner.principal, &version, &mut budget)
            .await
            .unwrap_err();
    assert!(refused.to_string().contains("differ"), "{refused}");
    let refused = tx.point_named("", &mut budget).await.unwrap_err();
    assert!(
        refused.to_string().contains("names more than one point"),
        "{refused}"
    );
    tx.execute("INSERT INTO event(type,mtime,objid) SELECT 'ci',mtime,(SELECT max(rid) FROM blob WHERE rid NOT IN (SELECT objid FROM event)) FROM event WHERE type='ci' LIMIT 1")
        .await
        .unwrap();
    let refused = tx
        .link_checkin(
            &owner.principal,
            &LinkCheckin {
                compartment: None,
                prefix: "",
            },
            limits(),
            (&mut budget, &mut parse),
        )
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("names more than one check-in"),
        "{refused}"
    );
    tx.rollback().await.unwrap();
}
