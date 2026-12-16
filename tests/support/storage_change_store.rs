//! Hold the unit controls of the private record store. They check the write of an artifact
//! entity, its declaration and its local rows, the refusals of the write, and the refusal
//! by the full proof of each changed row.
use super::*;
use crate::change_record::{CompartmentDeclaration, EntityId, EntityState, LogicalChange, Scope};
use crate::gest_value_validation::CanonicalValue;
use crate::storage::{InitializeOptions, Limits, PrivateIssueRequest};

/// The repository ID of the fixture host.
const HOST: &str = "0123456789abcdef0123456789abcdef01234567";

/// The K of the fixture project.
const PROJECT_K: &str = "0000000000000000000000000000000000000001";

/// The K of the fixture registry entity.
const K: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

/// The K of a second fixture entity.
const OTHER_K: &str = "b1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

/// One anchor commit of the fixture entry.
const ANCHOR: &str = "1111111111111111111111111111111111111111";

/// Supply finite ceilings that every fixture fits.
/// # Returns
/// Generous content, parser and SQL ceilings.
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

/// Give the date of every fixture artifact.
fn date() -> NativeDate {
    NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap()
}

/// Create a repository with one project, the project of each fixture entity.
/// # Arguments
/// * `path` - The absent repository file.
/// # Returns
/// The admitted owner.
async fn repository(path: &std::path::Path) -> LocalOwnerRepository {
    use serde_json::json;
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
    let project = crate::gest_project_values::project_from_values(
        crate::gest_project_values::ProjectValueInputs {
            gest_id: json!("k".repeat(32)),
            archived_at: json!(null),
            created_at: json!("2026-11-18T12:00:00Z"),
            updated_at: json!("2026-11-18T12:00:00Z"),
        },
    )
    .unwrap();
    let bytes = crate::gest_ticket::project_creation_bytes(
        &project,
        PROJECT_K.as_bytes(),
        b"agent",
        date(),
        65_536,
    )
    .unwrap();
    owner
        .create_private_issue(PrivateIssueRequest { artifact: &bytes }, limits())
        .await
        .unwrap();
    owner
}

/// Give the declaration of a fixture entry.
/// # Arguments
/// * `k` - The K of the entity.
/// * `letter` - The letter of its Gest ID.
/// * `anchor` - Its one anchor commit.
/// # Returns
/// The record.
fn declaration(k: &str, letter: &str, anchor: &str) -> Record {
    Record::Compartment(CompartmentDeclaration {
        registry: EntityId {
            key: letter.repeat(32),
            repository_id: HOST.into(),
            ticket_uuid: k.into(),
        },
        backend: Backend::Git,
        role: Role::Code,
        object_format: Some(ObjectFormat::Sha1),
        anchor_commits: vec![anchor.into()],
    })
}

/// Emit the creation of a fixture entity.
/// # Arguments
/// * `k` - The K.
/// * `letter` - The letter of its Gest ID.
/// * `declared` - The payload hash of its declaration, or `None` for a plain artifact.
/// # Returns
/// The creation bytes.
fn entity(k: &str, letter: &str, declared: Option<&str>) -> Vec<u8> {
    entity_titled(k, letter, declared, &format!("proj-{letter}"))
}

/// Emit the creation of a fixture entity with a given title.
/// # Arguments
/// * `k` - The K.
/// * `letter` - The letter of its Gest ID.
/// * `declared` - The payload hash of its declaration, or `None` for a plain artifact.
/// * `title` - The title, which is the label of a registry entry.
/// # Returns
/// The creation bytes.
fn entity_titled(k: &str, letter: &str, declared: Option<&str>, title: &str) -> Vec<u8> {
    entity_with(k, letter, declared, title, None)
}

/// Emit the creation of a native compartment, which holds its path patterns.
/// # Arguments
/// * `k` - The K.
/// * `letter` - The letter of its Gest ID.
/// * `declared` - The payload hash of its declaration.
/// * `paths` - Its path patterns.
/// # Returns
/// The creation bytes.
fn native_entity(k: &str, letter: &str, declared: &str, paths: &[&str]) -> Vec<u8> {
    let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
    entity_with(
        k,
        letter,
        Some(declared),
        &format!("proj-{letter}"),
        Some(&paths),
    )
}

/// Emit the creation of a fixture entity.
/// # Arguments
/// * `k` - The K.
/// * `letter` - The letter of its Gest ID.
/// * `declared` - The payload hash of its declaration, or `None` for a plain artifact.
/// * `title` - The title, which is the label of a registry entry.
/// * `paths` - The path patterns of a native compartment, or `None`.
/// # Returns
/// The creation bytes.
fn entity_with(
    k: &str,
    letter: &str,
    declared: Option<&str>,
    title: &str,
    paths: Option<&[String]>,
) -> Vec<u8> {
    use serde_json::json;
    let artifact = crate::gest_artifact_values::artifact_from_values(
        crate::gest_artifact_values::ArtifactValueInputs {
            gest_id: json!(letter.repeat(32)),
            project_id: json!("k".repeat(32)),
            title: json!(title),
            body: json!(""),
            metadata: json!({}),
            archived_at: json!(null),
            created_at: json!("2026-11-18T12:00:00Z"),
            updated_at: json!("2026-11-18T12:00:00Z"),
        },
    )
    .unwrap();
    match (declared, paths) {
        (Some(hash), Some(paths)) => crate::gest_ticket::compartment_creation_bytes(
            &artifact,
            hash,
            paths,
            k.as_bytes(),
            b"agent",
            date(),
            65_536,
        ),
        (Some(hash), None) => crate::gest_ticket::registry_creation_bytes(
            &artifact,
            hash,
            k.as_bytes(),
            b"agent",
            date(),
            65_536,
        ),
        (None, _) => crate::gest_ticket::artifact_creation_bytes(
            &artifact,
            k.as_bytes(),
            b"agent",
            date(),
            65_536,
        ),
    }
    .unwrap()
}

/// Give the payload hash of a record.
fn hash_of(record: &Record) -> String {
    payload_hash(&encode_checked(record).unwrap())
}

/// Give a location of a fixture entry.
/// # Arguments
/// * `letter` - The letter of the registry ID.
/// * `root` - The absolute root.
/// # Returns
/// The location.
fn location(letter: &str, root: &str) -> SourceLocation {
    SourceLocation {
        location_id: "z".repeat(32),
        registry_id: letter.repeat(32),
        root_path_hex: to_hex(root.as_bytes()),
        common_dir_hex: to_hex(format!("{root}/.git").as_bytes()),
        device: "53".into(),
        inode: "1234".into(),
    }
}

/// Give a logical change on the ticket of the fixture entity, which names another entity.
fn logical_change() -> Record {
    let name = "c".repeat(64);
    Record::LogicalChange(LogicalChange {
        change_id: EntityId {
            key: "q".repeat(32),
            repository_id: HOST.into(),
            ticket_uuid: K.into(),
        },
        entity_state: EntityState {
            repository_id: HOST.into(),
            key: "q".repeat(32),
            ticket_uuid: K.into(),
            contributor_ids: vec![name.clone()],
            alias_groups: vec![vec![name]],
            scope: Scope::Combined,
        },
        source_repository: None,
        planned_base: None,
        supersedes: vec![],
    })
}

/// Write records and local rows with no new entity.
/// # Arguments
/// * `owner` - The owner.
/// * `entities` - The creations of new entities.
/// * `records` - The records.
/// * `locations` - The new locations.
/// * `defaults` - The new defaults.
/// # Returns
/// The result of the write.
async fn write(
    owner: &mut LocalOwnerRepository,
    entities: &[Vec<u8>],
    records: &[Record],
    locations: &[SourceLocation],
    defaults: &[DefaultLocation],
) -> Result<Vec<RecordReference>, StorageError> {
    owner
        .write_private_records(
            PrivateRecordWrite {
                entities,
                records,
                date: date(),
                user: "agent",
                locations,
                defaults,
            },
            limits(),
        )
        .await
}

/// Write one entry: its entity, its declaration, its location and its default.
/// # Arguments
/// * `owner` - The owner.
/// * `k` - The K of the entity.
/// * `letter` - The letter of its Gest ID.
/// * `anchor` - Its anchor commit.
/// # Returns
/// The result of the write.
async fn add(
    owner: &mut LocalOwnerRepository,
    k: &str,
    letter: &str,
    anchor: &str,
) -> Result<Vec<RecordReference>, StorageError> {
    let record = declaration(k, letter, anchor);
    let creation = entity(k, letter, Some(&hash_of(&record)));
    let root = format!("/src/{letter}");
    let mut place = location(letter, &root);
    place.location_id = letter.repeat(32);
    let default = DefaultLocation {
        registry_id: letter.repeat(32),
        path: root,
    };
    write(owner, &[creation], &[record], &[place], &[default]).await
}

/// Read every table through the owner's own connection.
/// # Arguments
/// * `owner` - An owner with no open transaction.
/// # Returns
/// Each table with its rows, in a fixed order.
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
/// # Arguments
/// * `owner` - The owner whose repository changes.
/// * `sql` - Fixture statements, separated by semicolons.
async fn tamper(owner: &mut LocalOwnerRepository, sql: &str) {
    let mut tx = owner.store.begin_write().await.unwrap();
    for statement in sql.split(';') {
        tx.execute(statement).await.unwrap();
    }
    tx.commit().await.unwrap();
}

/// Store a carrier of a record on a K with the rows that the writer stores, as a forged
/// write would.
/// # Arguments
/// * `owner` - The owner.
/// * `record` - The record.
/// * `k` - The K that the carrier targets.
async fn forge(owner: &mut LocalOwnerRepository, record: &Record, k: &str) {
    forge_at(owner, record, k, &"m".repeat(32), 1).await;
}

/// Store a carrier of a record on a K with the rows that the writer stores, as a forged
/// write would.
/// # Arguments
/// * `owner` - The owner.
/// * `record` - The record.
/// * `k` - The K that the carrier targets.
/// * `key` - The Gest ID of the entity of K.
/// * `seconds` - The D card of the carrier, in seconds after the fixture date.
async fn forge_at(
    owner: &mut LocalOwnerRepository,
    record: &Record,
    k: &str,
    key: &str,
    seconds: i128,
) {
    let payload = crate::change_record::encode(record);
    let hash = payload_hash(&payload);
    let next =
        NativeDate::from_epoch_nanos(date().epoch_nanos() + seconds * 1_000_000_000).unwrap();
    let carrier = carrier_bytes(record.kind(), &hash, k, next, "agent").unwrap();
    let mut budget = Budget::new(limits().admission.content).unwrap();
    let mut sql = SqlWork {
        rows: 1000,
        bytes: 1 << 20,
    };
    let principal = &owner.principal;
    let mut tx = owner.store.begin_write().await.unwrap();
    tx.execute("INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)")
        .await
        .unwrap();
    tx.execute_bound(super::super::GOSSIL_RECEIVE, vec![])
        .await
        .unwrap();
    let carrier_name = native_name(&carrier, &mut budget).unwrap();
    tx.put_private_file_content_budget_with_sql(principal, &hash, &payload, &mut budget, &mut sql)
        .await
        .unwrap();
    let rid = tx
        .put_private_file_content_budget_with_sql(
            principal,
            &carrier_name,
            &carrier,
            &mut budget,
            &mut sql,
        )
        .await
        .unwrap();
    let mut parse = ParseWork::new(limits().admission.parser).unwrap();
    let julian = parse_recording_budgeted(&mut tx, &carrier, &mut parse, &mut budget)
        .await
        .unwrap()
        .date()
        .unwrap();
    let kind = record.kind().as_str();
    let name = filename(kind, &hash);
    let user = Value::Text("agent".into());
    let rows: [(&'static str, Vec<Value>); 4] = [
        (
            ATTACHMENT,
            vec![
                Value::Integer(rid),
                Value::Real(julian),
                Value::Text(hash.clone()),
                Value::Text(k.into()),
                Value::Text(name.clone()),
                user.clone(),
            ],
        ),
        (
            LATEST,
            vec![Value::Text(k.into()), Value::Text(name.clone())],
        ),
        (
            EVENT,
            vec![
                Value::Real(julian),
                Value::Integer(rid),
                user,
                Value::Text(attachment_comment(&hash, &name, k)),
            ],
        ),
        (
            CHANGE_RECORD,
            vec![
                Value::Text(hash),
                Value::Text(kind.into()),
                Value::Text(k.into()),
                Value::Text(carrier_name),
                Value::Text(key.into()),
            ],
        ),
    ];
    tx.execute("UPDATE blob SET rcvid=(SELECT max(rcvid) FROM rcvfrom) WHERE rcvid IS NULL")
        .await
        .unwrap();
    for (statement, values) in rows {
        tx.execute_bound(statement, values).await.unwrap();
    }
    tx.commit().await.unwrap();
}

/// The event comment and the hex and value helpers follow Fossil and the schema.
#[test]
fn the_helpers_follow_fossil() {
    let hash = "a".repeat(64);
    assert_eq!(
        attachment_comment(&hash, "x<&>\"'.json", K),
        format!(
            "Add attachment [/artifact/{}|x&lt;&amp;&gt;&quot;&#39;.json] to ticket [{}|{}]",
            "a".repeat(16),
            &K[..16],
            &K[..10]
        )
    );
    assert_eq!(to_hex(b"/a\xff"), "2f61ff");
    assert_eq!(from_hex("2f61ff"), Some(b"/a\xff".to_vec()));
    for bad in ["2f6", "2F61", "zz"] {
        assert_eq!(from_hex(bad), None, "{bad}");
    }
    assert!(path_hex(&Value::Text(to_hex(b"/a"))));
    for bad in [to_hex(b"a"), to_hex(b"/a\0"), String::new()] {
        assert!(!path_hex(&Value::Text(bad)));
    }
    assert!(!path_hex(&Value::Null));
    assert!(decimal(&Value::Text("0".into())));
    for bad in ["", "1a", &"1".repeat(21)] {
        assert!(!decimal(&Value::Text(bad.into())), "{bad}");
    }
    assert!(!decimal(&Value::Integer(1)));
    assert_eq!(
        text(Some(&Value::Integer(1))).unwrap_err().operation,
        DIFFERS
    );
    assert_eq!(integer(Some(&Value::Null)).unwrap_err().operation, DIFFERS);
    assert_eq!(
        location("m", "/r").root_path(),
        Some(std::path::PathBuf::from("/r"))
    );
    let mut odd = location("m", "/r");
    odd.root_path_hex = "x".into();
    assert_eq!(odd.root_path(), None);
    assert!(valid_record(b"{}", "h").is_err());
    let agentic = CompartmentDeclaration {
        registry: EntityId {
            key: "m".repeat(32),
            repository_id: HOST.into(),
            ticket_uuid: K.into(),
        },
        backend: Backend::Native,
        role: Role::Agentic,
        object_format: None,
        anchor_commits: vec![],
    };
    let row = derived_rows(&Record::Compartment(agentic.clone()), "agent", "h").unwrap();
    assert_eq!(row[3], Value::Text("agentic".into()));
    assert_eq!(row[6], Value::Null);
    let code = Record::Compartment(CompartmentDeclaration {
        role: Role::Code,
        ..agentic.clone()
    });
    assert_eq!(
        derived_rows(&code, "c", "h").unwrap()[4],
        Value::Text("native".into())
    );
    let sha256 = Record::Compartment(CompartmentDeclaration {
        backend: Backend::Git,
        role: Role::Code,
        object_format: Some(ObjectFormat::Sha256),
        ..agentic
    });
    assert_eq!(
        derived_rows(&sha256, "c", "h").unwrap()[6],
        Value::Text("sha256".into())
    );
    assert!(derived_rows(&logical_change(), "c", "h").is_none());
}

/// A write stores the entity, the declaration and the local rows, the full proof admits
/// them, the list reads them, and the same declaration again writes nothing.
#[tokio::test]
async fn an_entry_round_trips_and_its_declaration_is_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let refs = add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let record = declaration(K, "m", ANCHOR);
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].payload, hash_of(&record));
    let summary = owner.verify(limits().admission).await.unwrap();
    assert_eq!(summary.issues, 1, "an entity is no issue");
    let entries = owner.source_entries(limits().admission).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].registry_id, "m".repeat(32));
    assert_eq!(entries[0].label, "proj-m");
    assert_eq!(entries[0].backend, "git");
    assert_eq!(entries[0].object_format.as_deref(), Some("sha1"));
    assert_eq!(entries[0].ticket, K);
    assert_eq!(entries[0].declaration, refs[0].payload);
    assert_eq!(entries[0].anchors, vec![ANCHOR.to_owned()]);
    assert_eq!(entries[0].locations.len(), 1);
    assert_eq!(entries[0].locations[0].root_path_hex, to_hex(b"/src/m"));
    let before = snapshot(&mut owner).await;
    let again = write(&mut owner, &[], &[record.clone(), record], &[], &[])
        .await
        .unwrap();
    assert_eq!(again, vec![refs[0].clone(), refs[0].clone()]);
    assert_eq!(snapshot(&mut owner).await, before);
    // A second entry with its own anchor passes.
    add(
        &mut owner,
        OTHER_K,
        "n",
        "2222222222222222222222222222222222222222",
    )
    .await
    .unwrap();
    owner.verify(limits().admission).await.unwrap();
    assert_eq!(
        owner
            .source_entries(limits().admission)
            .await
            .unwrap()
            .len(),
        2
    );
}

/// A write of a second location alone, with the declaration that is already stored,
/// writes no receive record, so `verify` still admits the file.
#[tokio::test]
async fn a_second_location_alone_keeps_verify_passing() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let mut second = location("m", "/src/m2");
    second.location_id = "y".repeat(32);
    second.common_dir_hex = to_hex(b"/src/m/.git");
    let record = declaration(K, "m", ANCHOR);
    write(&mut owner, &[], &[record], &[second.clone()], &[])
        .await
        .unwrap();
    let mut third = location("m", "/src/m3");
    third.location_id = "x".repeat(32);
    third.common_dir_hex = to_hex(b"/src/m/.git");
    write(&mut owner, &[], &[], &[third], &[]).await.unwrap();
    owner.verify(limits().admission).await.unwrap();
    let entries = owner.source_entries(limits().admission).await.unwrap();
    assert_eq!(entries[0].locations.len(), 3);
}

/// A root near the length that Linux allows, 4096 bytes, is stored and admitted.
#[tokio::test]
async fn a_long_root_is_stored_and_admitted() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let record = declaration(K, "m", ANCHOR);
    let creation = entity(K, "m", Some(&hash_of(&record)));
    let root = format!("/src/{}", "d/".repeat(2040));
    let root = root.trim_end_matches('/').to_owned();
    let place = location("m", &root);
    let default = DefaultLocation {
        registry_id: "m".repeat(32),
        path: root.clone(),
    };
    write(&mut owner, &[creation], &[record], &[place], &[default])
        .await
        .unwrap();
    owner.verify(limits().admission).await.unwrap();
    let entries = owner.source_entries(limits().admission).await.unwrap();
    assert_eq!(
        entries[0].locations[0].root_path_hex,
        to_hex(root.as_bytes())
    );
}

/// A label names one compartment. The write refuses a second entry with the label of a
/// stored entry, and `verify` refuses two stored entries with one label.
#[tokio::test]
async fn a_label_names_one_entry() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    // The fixture entity of the letter n takes the title of the letter m.
    let record = declaration(OTHER_K, "n", "2222222222222222222222222222222222222222");
    let same = entity_titled(OTHER_K, "n", Some(&hash_of(&record)), "proj-m");
    let refused = write(
        &mut owner,
        std::slice::from_ref(&same),
        std::slice::from_ref(&record),
        &[],
        &[],
    )
    .await
    .unwrap_err();
    assert!(refused.to_string().contains("label proj-m"), "{refused}");
    // A stored row of another name lets the write pass, and the restored name then
    // shows two entries with one label to the proof.
    let first = "m".repeat(32);
    tamper(
        &mut owner,
        &format!("UPDATE g_compartment SET name='other' WHERE compartment_id='{first}'"),
    )
    .await;
    write(&mut owner, &[same], &[record], &[], &[])
        .await
        .unwrap();
    tamper(
        &mut owner,
        &format!("UPDATE g_compartment SET name='proj-m' WHERE compartment_id='{first}'"),
    )
    .await;
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(refused.to_string().contains("label proj-m"), "{refused}");
}

/// The write and `verify` refuse a registry entry with a fixed name of a compartment.
#[tokio::test]
async fn a_fixed_name_is_no_label() {
    for fixed in ["main", "issues"] {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        let record = declaration(K, "m", ANCHOR);
        let creation = entity_titled(K, "m", Some(&hash_of(&record)), fixed);
        let refused = write(&mut owner, &[creation], &[record], &[], &[])
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains(&format!("label {fixed}")),
            "{refused}"
        );
    }
}

/// A plain artifact entity, with no declaration, is stored and admitted, and two in one
/// write share one receipt.
#[tokio::test]
async fn plain_artifact_entities_are_admitted() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let refs = write(
        &mut owner,
        &[entity(OTHER_K, "n", None), entity(K, "m", None)],
        &[],
        &[],
        &[],
    )
    .await
    .unwrap();
    assert!(refs.is_empty());
    owner.verify(limits().admission).await.unwrap();
    assert!(
        owner
            .source_entries(limits().admission)
            .await
            .unwrap()
            .is_empty()
    );
    // An empty write writes nothing.
    let before = snapshot(&mut owner).await;
    assert!(
        write(&mut owner, &[], &[], &[], &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(snapshot(&mut owner).await, before);
}

/// The write refuses each request that breaks a rule, and writes nothing.
#[tokio::test]
async fn the_write_refuses_each_broken_rule() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let before = snapshot(&mut owner).await;
    let message =
        |result: Result<Vec<RecordReference>, StorageError>| result.unwrap_err().to_string();
    let shared = message(add(&mut owner, OTHER_K, "n", ANCHOR).await);
    assert!(
        shared.contains("already holds the anchor commit"),
        "{shared}"
    );
    let late = declaration(K, "m", "3333333333333333333333333333333333333333");
    let late = message(write(&mut owner, &[], &[late], &[], &[]).await);
    assert!(late.contains("is stored with its new entity"), "{late}");
    let other = declaration(OTHER_K, "n", "4444444444444444444444444444444444444444");
    let plain = entity(OTHER_K, "n", None);
    let unnamed = message(
        write(
            &mut owner,
            std::slice::from_ref(&plain),
            std::slice::from_ref(&other),
            &[],
            &[],
        )
        .await,
    );
    assert!(
        unnamed.contains("is not the one that the entity"),
        "{unnamed}"
    );
    let named = entity(OTHER_K, "n", Some(&hash_of(&other)));
    let missing = message(write(&mut owner, &[named], &[], &[], &[]).await);
    assert!(
        missing.contains("needs its declaration in the same write"),
        "{missing}"
    );
    let twice = message(write(&mut owner, &[plain.clone(), plain], &[], &[], &[]).await);
    assert!(twice.contains("share one ticket"), "{twice}");
    let project = crate::gest_project_values::project_from_values(
        crate::gest_project_values::ProjectValueInputs {
            gest_id: serde_json::json!("p".repeat(32)),
            archived_at: serde_json::json!(null),
            created_at: serde_json::json!("2026-11-18T12:00:00Z"),
            updated_at: serde_json::json!("2026-11-18T12:00:00Z"),
        },
    )
    .unwrap();
    let project = crate::gest_ticket::project_creation_bytes(
        &project,
        OTHER_K.as_bytes(),
        b"agent",
        date(),
        65_536,
    )
    .unwrap();
    let project = message(write(&mut owner, &[project], &[], &[], &[]).await);
    assert!(project.contains("artifact entities only"), "{project}");
    let issue = owner
        .create_private_issue(
            PrivateIssueRequest {
                artifact: &entity(OTHER_K, "n", Some(&hash_of(&other))),
            },
            limits(),
        )
        .await
        .unwrap_err();
    assert!(
        issue.to_string().contains("by write_private_records"),
        "{issue}"
    );
    // A change is stored only with its new entity.
    let kind = message(write(&mut owner, &[], &[logical_change()], &[], &[]).await);
    assert!(kind.contains("stored with its new entity"), "{kind}");
    let stray = location("o", "/src/o");
    let located = message(write(&mut owner, &[], &[], &[stray], &[]).await);
    assert!(located.contains("g_source_location"), "{located}");
    let elsewhere = DefaultLocation {
        registry_id: "m".repeat(32),
        path: "/elsewhere".into(),
    };
    let defaulted = message(write(&mut owner, &[], &[], &[], &[elsewhere]).await);
    assert!(defaulted.contains("g_git_checkout"), "{defaulted}");
    assert_eq!(snapshot(&mut owner).await, before);
}

/// The full proof refuses each changed row of an entry.
#[tokio::test]
async fn verify_refuses_each_changed_record_row() {
    let payload = hash_of(&declaration(K, "m", ANCHOR));
    let attachment = "unsupported nonempty table: attachment";
    let cases = [
        ("the attachment user", "UPDATE attachment SET user='other'".to_owned(), DIFFERS),
        ("the attachment comment", "UPDATE attachment SET comment='c'".to_owned(), DIFFERS),
        ("the latest flag", "UPDATE attachment SET isLatest=0".to_owned(), DIFFERS),
        ("the attachment date", "UPDATE attachment SET mtime=mtime+1".to_owned(), DIFFERS),
        ("the attachment source", "UPDATE attachment SET src='x'".to_owned(), DIFFERS),
        ("a forged carrier name", "UPDATE attachment SET filename='gossil-compartment-x.json'".to_owned(), DIFFERS),
        ("the event comment", "UPDATE event SET comment='other' WHERE comment GLOB 'Add attachment*'".to_owned(), "recording native projection differs"),
        ("the event date", "UPDATE event SET mtime=mtime+1 WHERE comment GLOB 'Add attachment*'".to_owned(), "recording native projection differs"),
        ("the event type", "UPDATE event SET type='w' WHERE comment GLOB 'Add attachment*'".to_owned(), "recording native projection differs"),
        ("the change record status", "UPDATE g_change_record SET status='invalid'".to_owned(), DIFFERS),
        ("the change record key", "UPDATE g_change_record SET change_key='other'".to_owned(), DIFFERS),
        ("a second change record", format!("INSERT INTO g_change_record SELECT scope_key,payload_hash,record_kind,'{OTHER_K}',carrier_hash,change_key,status,diagnostic FROM g_change_record"), DIFFERS),
        ("the compartment name", "UPDATE g_compartment SET name='other' WHERE declaration_payload IS NOT NULL".to_owned(), "stored compartment rows differ"),
        // The location of the entry then names no declared entry, which each command refuses
        // first.
        ("no compartment row", "DELETE FROM g_compartment WHERE declaration_payload IS NOT NULL".to_owned(), "g_source_location"),
        ("the artifact title", "UPDATE g_gest_artifacts SET title='other'".to_owned(), "differ"),
        ("no artifact row", "DELETE FROM g_gest_artifacts".to_owned(), "differ"),
        ("a public carrier", "DELETE FROM private WHERE rid=(SELECT attachid FROM attachment)".to_owned(), "Do not push this file"),
        ("a public payload", format!("DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{payload}')"), "is half published"),
        ("a deleted payload", format!("DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{payload}');DELETE FROM g_private_ledger WHERE rid=(SELECT rid FROM blob WHERE uuid='{payload}');DELETE FROM blob WHERE uuid='{payload}'"), "which the repository does not hold"),
        ("a purged payload", format!("DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{payload}');DELETE FROM blob WHERE uuid='{payload}'"), "which no artifact holds"),
        ("a carrier on a project ticket", format!("UPDATE attachment SET target='{PROJECT_K}'"), attachment),
        ("no carrier", "DELETE FROM event WHERE objid=(SELECT attachid FROM attachment);DELETE FROM g_change_record;DELETE FROM attachment".to_owned(), "names a declaration that no carrier"),
        // The default then names no root, which each command refuses first.
        ("a relative root", format!("UPDATE g_source_location SET root_path_hex='{}'", to_hex(b"src")), "g_git_checkout"),
        ("a relative root, no default", format!("DELETE FROM g_git_checkout;UPDATE g_source_location SET root_path_hex='{}'", to_hex(b"src")), "a row of g_source_location names no location"),
        ("a second common folder", format!("INSERT INTO g_source_location SELECT owner_id,'{}',registry_id,'{}','{}',device,inode FROM g_source_location", "y".repeat(32), to_hex(b"/other"), to_hex(b"/other/.git")), "g_source_location"),
        ("a default of another path", "UPDATE g_git_checkout SET path='/other'".to_owned(), "g_git_checkout"),
    ];
    for (case, sql, expected) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        add(&mut owner, K, "m", ANCHOR).await.unwrap();
        tamper(&mut owner, &sql).await;
        let refused = owner.verify(limits().admission).await.unwrap_err();
        assert!(refused.to_string().contains(expected), "{case}: {refused}");
    }
}

/// The full proof refuses a second declaration on one K, a record of a later kind, a
/// declaration of another host and a carrier before its ticket.
#[tokio::test]
async fn verify_refuses_a_forged_carrier() {
    let host = Record::Compartment(CompartmentDeclaration {
        registry: EntityId {
            key: "m".repeat(32),
            repository_id: "f".repeat(40),
            ticket_uuid: K.into(),
        },
        backend: Backend::Git,
        role: Role::Code,
        object_format: Some(ObjectFormat::Sha1),
        anchor_commits: vec![ANCHOR.into()],
    });
    let cases = [
        (
            "a second declaration",
            declaration(K, "m", "5555555555555555555555555555555555555555"),
            "is not the declaration that the entity",
        ),
        (
            "a logical change of another entity",
            logical_change(),
            "the logical change on the ticket",
        ),
        ("another host", host, "names another entity or repository"),
    ];
    for (case, record, expected) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        add(&mut owner, K, "m", ANCHOR).await.unwrap();
        forge(&mut owner, &record, K).await;
        let refused = owner.verify(limits().admission).await.unwrap_err();
        assert!(refused.to_string().contains(expected), "{case}: {refused}");
    }
    // A carrier that targets no entity, and one whose bytes are not a carrier.
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    tamper(
        &mut owner,
        &format!("UPDATE attachment SET target='{OTHER_K}';INSERT INTO ticket(tkt_uuid,gossil_kind) VALUES('{OTHER_K}','artifact')"),
    )
    .await;
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(refused.to_string().contains("differ"), "{refused}");
}

/// The full proof refuses two entries that share an anchor commit, which the write
/// refuses too.
#[tokio::test]
async fn verify_refuses_two_entries_that_share_an_anchor() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    // Hide the first entry from the check of the write, then show it again.
    tamper(
        &mut owner,
        "CREATE TEMP TABLE hidden AS SELECT * FROM g_compartment WHERE declaration_payload IS NOT NULL;DELETE FROM g_compartment WHERE declaration_payload IS NOT NULL;CREATE TEMP TABLE places AS SELECT * FROM g_source_location;DELETE FROM g_source_location;CREATE TEMP TABLE defaults AS SELECT * FROM g_git_checkout;DELETE FROM g_git_checkout",
    )
    .await;
    add(&mut owner, OTHER_K, "n", ANCHOR).await.unwrap();
    tamper(
        &mut owner,
        "INSERT INTO g_compartment SELECT * FROM hidden;INSERT INTO g_source_location SELECT * FROM places;INSERT INTO g_git_checkout SELECT * FROM defaults;DROP TABLE hidden;DROP TABLE places;DROP TABLE defaults",
    )
    .await;
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains(&format!("share the anchor commit {ANCHOR}")),
        "{refused}"
    );
}

/// Store the payload bytes of a record as a private blob under a receive record of
/// Gossil, with no carrier, as a forged or interrupted write would leave it.
/// # Arguments
/// * `owner` - The owner.
/// * `record` - The record whose payload is stored.
async fn store_payload(owner: &mut LocalOwnerRepository, record: &Record) {
    let payload = encode_checked(record).unwrap();
    let hash = payload_hash(&payload);
    let mut budget = Budget::new(limits().admission.content).unwrap();
    let mut sql = SqlWork {
        rows: 1000,
        bytes: 1 << 20,
    };
    let principal = &owner.principal;
    let mut tx = owner.store.begin_write().await.unwrap();
    tx.execute("INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)")
        .await
        .unwrap();
    tx.execute_bound(super::super::GOSSIL_RECEIVE, vec![])
        .await
        .unwrap();
    tx.put_private_file_content_budget_with_sql(principal, &hash, &payload, &mut budget, &mut sql)
        .await
        .unwrap();
    tx.execute("UPDATE blob SET rcvid=(SELECT max(rcvid) FROM rcvfrom) WHERE rcvid IS NULL")
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// Emit an artifact creation of the fixture entity with changed fields.
/// # Arguments
/// * `gest_id` - Text in place of the Gest ID, if any.
/// * `declared` - The JSON value of a `gossil_declaration` field, if any.
/// # Returns
/// The creation bytes.
fn crafted_entity(gest_id: Option<&str>, declared: Option<&serde_json::Value>) -> Vec<u8> {
    use serde_json::json;
    let artifact = crate::gest_artifact_values::artifact_from_values(
        crate::gest_artifact_values::ArtifactValueInputs {
            gest_id: json!("m".repeat(32)),
            project_id: json!("k".repeat(32)),
            title: json!("proj"),
            body: json!(""),
            metadata: json!({}),
            archived_at: json!(null),
            created_at: json!("2026-11-18T12:00:00Z"),
            updated_at: json!("2026-11-18T12:00:00Z"),
        },
    )
    .unwrap();
    let mut fields: Vec<_> = crate::gest_artifact_values::canonical_artifact_fields(&artifact)
        .into_iter()
        .collect();
    if let Some(id) = gest_id {
        fields[3].1 = CanonicalValue::Bounded(Some(id.into()));
    }
    if let Some(value) = declared {
        fields.push(("gossil_declaration", CanonicalValue::Json(value)));
    }
    crate::gest_ticket::creation_bytes(b"artifact", &fields, K.as_bytes(), b"agent", date(), 65_536)
        .unwrap()
}

/// Check that the full proof refuses each of these with its own refusal. They are a carrier
/// with no event row, a carrier whose blob is the creation of its entity, a public payload
/// with a receipt, a carrier stored before its ticket and a default path that is not text.
/// They are also an attachment that the pages of carriers do not reach, an artifact row that
/// no entity gives, and more attachments than the parser entries allow.
#[tokio::test]
async fn verify_refuses_each_broken_carrier() {
    let payload = hash_of(&declaration(K, "m", ANCHOR));
    let entity_rid = "SELECT x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='tkt-a1b2c3d4e5f60718293a4b5c6d7e8f9012345678'";
    let cases = [
        (
            "no event row",
            "DELETE FROM event WHERE comment GLOB 'Add attachment*'".to_owned(),
            "recording native projection differs",
        ),
        (
            "the creation as the carrier",
            format!("UPDATE attachment SET attachid=({entity_rid})"),
            "is not the carrier of a Gossil record: cards are not exactly A, D, U and Z",
        ),
        (
            "a public payload with no ledger row",
            format!(
                "DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{payload}');DELETE FROM g_private_ledger WHERE rid=(SELECT rid FROM blob WHERE uuid='{payload}')"
            ),
            "is public",
        ),
        (
            "a carrier before its ticket",
            format!(
                "CREATE TEMP TABLE e AS SELECT ({entity_rid}) AS old,(SELECT max(rid)+10 FROM blob) AS new;UPDATE blob SET rid=(SELECT new FROM e) WHERE rid=(SELECT old FROM e);UPDATE private SET rid=(SELECT new FROM e) WHERE rid=(SELECT old FROM e);UPDATE g_private_ledger SET rid=(SELECT new FROM e) WHERE rid=(SELECT old FROM e);UPDATE tagxref SET rid=(SELECT new FROM e) WHERE rid=(SELECT old FROM e);UPDATE event SET objid=(SELECT new FROM e) WHERE objid=(SELECT old FROM e);UPDATE ticketchng SET tkt_rid=(SELECT new FROM e) WHERE tkt_rid=(SELECT old FROM e);UPDATE g_admitted SET rid=(SELECT max(rid) FROM blob);DROP TABLE e"
            ),
            "comes before the ticket",
        ),
        (
            "a default path that is not text",
            "UPDATE g_git_checkout SET path=CAST(path AS BLOB)".to_owned(),
            "g_git_checkout",
        ),
        (
            "an attachment below the first page",
            format!(
                "INSERT INTO private(rid) VALUES(-9223372036854775808);INSERT INTO attachment(attachid,mtime,src,target,filename,comment,user) VALUES(-9223372036854775808,1,'x','{K}','f','','u')"
            ),
            DIFFERS,
        ),
        (
            "a second artifact row",
            format!(
                "INSERT INTO g_gest_artifacts SELECT scope_key,'{}',project_id,title,body,metadata,archived_at,created_at,updated_at FROM g_gest_artifacts",
                "n".repeat(32)
            ),
            "stored issue rows differ from the ticket artifact",
        ),
        (
            "more attachments than parser entries",
            format!(
                "INSERT INTO private(rid) WITH RECURSIVE n(i) AS (SELECT 100000 UNION ALL SELECT i+1 FROM n WHERE i<109000) SELECT i FROM n;INSERT INTO attachment(attachid,mtime,src,target,filename,comment,user) SELECT rid,1,'x','{K}','f','','u' FROM private WHERE rid>=100000"
            ),
            "recording SQL count limit",
        ),
    ];
    for (case, sql, expected) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        add(&mut owner, K, "m", ANCHOR).await.unwrap();
        tamper(&mut owner, &sql).await;
        let refused = owner.verify(limits().admission).await.unwrap_err();
        assert!(refused.to_string().contains(expected), "{case}: {refused}");
    }
}

/// The full proof refuses a carrier on the fixture K whose payload is a declaration of
/// another K.
#[tokio::test]
async fn verify_refuses_a_carrier_whose_payload_targets_another_ticket() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let other = declaration(OTHER_K, "n", "5555555555555555555555555555555555555555");
    forge(&mut owner, &other, K).await;
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("is not the carrier of a Gossil record: target is not the K of the record"),
        "{refused}"
    );
}

/// The list refuses a location whose device is not text, and the full proof refuses it
/// too.
#[tokio::test]
async fn a_location_that_is_not_text_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    tamper(
        &mut owner,
        "UPDATE g_source_location SET device=CAST(device AS BLOB)",
    )
    .await;
    let listed = owner.source_entries(limits().admission).await.unwrap_err();
    assert_eq!(listed.operation, DIFFERS);
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused.to_string().contains("g_source_location"),
        "{refused}"
    );
}

/// One declaration given twice with its new entity is stored once, and both
/// references name that one carrier.
#[tokio::test]
async fn a_declaration_given_twice_is_stored_once() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let record = declaration(K, "m", ANCHOR);
    let creation = entity(K, "m", Some(&hash_of(&record)));
    let refs = write(&mut owner, &[creation], &[record.clone(), record], &[], &[])
        .await
        .unwrap();
    assert_eq!(refs.len(), 2);
    assert_eq!(refs[0], refs[1]);
    owner.verify(limits().admission).await.unwrap();
    let carriers = owner
        .store
        .begin_write()
        .await
        .unwrap()
        .query("SELECT count(*) FROM attachment")
        .await
        .unwrap();
    assert_eq!(carriers, vec![vec![Value::Integer(1)]]);
}

/// A write refuses a declaration whose payload bytes the repository already holds
/// without a carrier, and writes nothing.
#[tokio::test]
async fn the_write_refuses_a_payload_that_is_already_stored() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    store_payload(&mut owner, &declaration(K, "m", ANCHOR)).await;
    let before = snapshot(&mut owner).await;
    let refused = add(&mut owner, K, "m", ANCHOR).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "the payload {} is already stored, but not as a record on the ticket {K}",
            hash_of(&declaration(K, "m", ANCHOR))
        )
    );
    assert_eq!(snapshot(&mut owner).await, before);
}

/// A declared entry whose `g_compartment` row names the payload of another record kind
/// is refused by the write and by the list, and the write changes nothing.
#[tokio::test]
async fn an_entry_whose_declaration_is_another_kind_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    forge(&mut owner, &logical_change(), K).await;
    let change = hash_of(&logical_change());
    tamper(
        &mut owner,
        &format!(
            "UPDATE g_compartment SET declaration_payload='{change}' WHERE declaration_payload IS NOT NULL"
        ),
    )
    .await;
    let before = snapshot(&mut owner).await;
    let written = add(
        &mut owner,
        OTHER_K,
        "n",
        "6666666666666666666666666666666666666666",
    )
    .await
    .unwrap_err();
    assert_eq!(written.operation, DIFFERS);
    assert_eq!(snapshot(&mut owner).await, before);
    let listed = owner.source_entries(limits().admission).await.unwrap_err();
    assert_eq!(listed.operation, DIFFERS);
}

/// A native agentic entry has no location. A Git entry written after it gets its
/// location, the full proof admits both, and the list names each backend.
#[tokio::test]
async fn a_native_entry_and_a_git_entry_are_admitted() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let native = Record::Compartment(CompartmentDeclaration {
        registry: EntityId {
            key: "m".repeat(32),
            repository_id: HOST.into(),
            ticket_uuid: K.into(),
        },
        backend: Backend::Native,
        role: Role::Agentic,
        object_format: None,
        anchor_commits: vec![],
    });
    let creation = native_entity(K, "m", &hash_of(&native), &[".claude/*"]);
    write(&mut owner, &[creation], &[native], &[], &[])
        .await
        .unwrap();
    add(&mut owner, OTHER_K, "n", ANCHOR).await.unwrap();
    owner.verify(limits().admission).await.unwrap();
    let entries = owner.source_entries(limits().admission).await.unwrap();
    let backends: Vec<(&str, usize)> = entries
        .iter()
        .map(|entry| (entry.backend.as_str(), entry.locations.len()))
        .collect();
    assert_eq!(backends, vec![("native", 0), ("git", 1)]);
}

/// The write refuses an artifact creation whose Gest ID is not valid, and one whose
/// `gossil_declaration` is not a JSON string, as creations that this build does not
/// support.
#[tokio::test]
async fn the_write_refuses_an_entity_with_invalid_values() {
    let number = serde_json::json!(5);
    let cases = [
        (
            "an invalid Gest ID",
            crafted_entity(Some("not an id"), None),
        ),
        (
            "a declaration that is a number",
            crafted_entity(None, Some(&number)),
        ),
    ];
    for (case, bytes) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        let before = snapshot(&mut owner).await;
        let refused = write(&mut owner, &[bytes], &[], &[], &[])
            .await
            .unwrap_err();
        assert_eq!(
            refused.to_string(),
            "only one complete Gest task or project creation per ticket ID is supported in this build",
            "{case}"
        );
        assert_eq!(snapshot(&mut owner).await, before, "{case}");
    }
}

/// Give the declaration of a native compartment with the role `agentic`.
/// # Arguments
/// * `k` - The K of its entity.
/// * `letter` - The letter of its Gest ID.
/// # Returns
/// The record.
fn native(k: &str, letter: &str) -> Record {
    Record::Compartment(CompartmentDeclaration {
        registry: EntityId {
            key: letter.repeat(32),
            repository_id: HOST.into(),
            ticket_uuid: k.into(),
        },
        backend: Backend::Native,
        role: Role::Agentic,
        object_format: None,
        anchor_commits: vec![],
    })
}

/// The write refuses a native compartment without path patterns and a Git entry with
/// them, and changes nothing.
#[tokio::test]
async fn the_path_patterns_fit_the_backend() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let before = snapshot(&mut owner).await;
    let record = native(K, "m");
    let bare = entity(K, "m", Some(&hash_of(&record)));
    let refused = write(&mut owner, &[bare], &[record], &[], &[])
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("has no field gossil_paths"),
        "{refused}"
    );
    let record = declaration(K, "m", ANCHOR);
    let with = native_entity(K, "m", &hash_of(&record), &["x/*"]);
    let refused = write(&mut owner, &[with], &[record], &[], &[])
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("only a native compartment has"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
}

/// Only `main` has a config row, and the list reads the privacy of each compartment from
/// the registry. The full proof and the list refuse a row of `main` that differs, a
/// missing row of `main`, a row of a private compartment and a row of no compartment.
#[tokio::test]
async fn only_a_shared_compartment_has_a_config_row() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let record = native(K, "m");
    let creation = native_entity(K, "m", &hash_of(&record), &[".claude/*", "notes/*"]);
    write(&mut owner, &[creation], &[record], &[], &[])
        .await
        .unwrap();
    add(&mut owner, OTHER_K, "n", ANCHOR).await.unwrap();
    owner.verify(limits().admission).await.unwrap();
    let all = owner.compartments(limits().admission).await.unwrap();
    let facts: Vec<(&str, &str, Option<usize>)> = all
        .iter()
        .map(|entry| {
            (
                entry.name.as_str(),
                entry.privacy.as_str(),
                entry.paths.as_ref().map(Vec::len),
            )
        })
        .collect();
    assert!(facts.contains(&("main", "shared", None)), "{facts:?}");
    assert!(facts.contains(&("proj-m", "private", Some(2))), "{facts:?}");
    assert!(facts.contains(&("proj-n", "private", None)), "{facts:?}");
    let mut tx = owner.store.begin_write().await.unwrap();
    let rows = tx
        .query("SELECT name,value FROM config WHERE name GLOB 'gossil-compartment:*'")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    let value = format!(
        "{{\"id\":\"{HOST}\",\"privacy\":\"shared\",\"role\":\"code\",\"store\":\"native\"}}"
    );
    assert_eq!(
        rows,
        vec![vec![
            Value::Text("gossil-compartment:main".into()),
            Value::Text(value)
        ]]
    );
    let cases = [
        (
            "UPDATE config SET value=replace(value,'shared','private') WHERE name='gossil-compartment:main'",
            "does not hold",
        ),
        (
            "UPDATE config SET value=CAST(value AS BLOB) WHERE name='gossil-compartment:main'",
            "does not hold",
        ),
        (
            "DELETE FROM config WHERE name='gossil-compartment:main'",
            "has no config row gossil-compartment:main",
        ),
        (
            "UPDATE config SET value=NULL WHERE name='gossil-compartment:main'",
            "does not hold",
        ),
        (
            "INSERT INTO config(name,value,mtime) VALUES('gossil-compartment:proj-m','{}',0)",
            "gossil-compartment:proj-m names a private compartment",
        ),
        (
            "INSERT INTO config(name,value,mtime) VALUES('gossil-compartment:ghost','{}',0)",
            "gossil-compartment:ghost names no compartment",
        ),
    ];
    for (sql, expected) in cases {
        let copy = tempfile::tempdir().unwrap();
        let mut held = repository(&copy.path().join("repo")).await;
        let record = native(K, "m");
        let creation = native_entity(K, "m", &hash_of(&record), &[".claude/*"]);
        write(&mut held, &[creation], &[record], &[], &[])
            .await
            .unwrap();
        tamper(&mut held, sql).await;
        let refused = held.verify(limits().admission).await.unwrap_err();
        assert!(refused.to_string().contains(expected), "{sql}: {refused}");
        let listed = held.compartments(limits().admission).await.unwrap_err();
        assert!(listed.to_string().contains(expected), "{sql}: {listed}");
    }
}

/// The write refuses a native compartment that holds a pattern of another one, and the
/// full proof refuses two stored compartments that hold one pattern.
#[tokio::test]
async fn two_compartments_may_not_hold_one_pattern() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = native(K, "m");
    let creation = native_entity(K, "m", &hash_of(&first), &["a/*", "b/*"]);
    write(&mut owner, &[creation], &[first], &[], &[])
        .await
        .unwrap();
    let before = snapshot(&mut owner).await;
    let second = native(OTHER_K, "n");
    let creation = native_entity(OTHER_K, "n", &hash_of(&second), &["b/*"]);
    let refused = write(&mut owner, &[creation], &[second], &[], &[])
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("both hold the pattern"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    // Give the first compartment another pattern for the write, then restore it.
    tamper(
        &mut owner,
        &format!("UPDATE ticket SET gossil_paths='[\"c/*\"]' WHERE tkt_uuid='{K}'"),
    )
    .await;
    let second = native(OTHER_K, "n");
    let creation = native_entity(OTHER_K, "n", &hash_of(&second), &["b/*"]);
    write(&mut owner, &[creation], &[second], &[], &[])
        .await
        .unwrap();
    tamper(
        &mut owner,
        &format!("UPDATE ticket SET gossil_paths='[\"a/*\",\"b/*\"]' WHERE tkt_uuid='{K}'"),
    )
    .await;
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("both hold the pattern \"b/*\""),
        "{refused}"
    );
}

/// The write of a native compartment refuses a stored compartment whose ticket row holds
/// no valid list of patterns, and changes nothing.
#[tokio::test]
async fn the_write_refuses_a_stored_list_that_does_not_decode() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let first = native(K, "m");
    let creation = native_entity(K, "m", &hash_of(&first), &["a/*"]);
    write(&mut owner, &[creation], &[first], &[], &[])
        .await
        .unwrap();
    for value in ["NULL", "'[1]'"] {
        tamper(
            &mut owner,
            &format!("UPDATE ticket SET gossil_paths={value} WHERE tkt_uuid='{K}'"),
        )
        .await;
        let before = snapshot(&mut owner).await;
        let second = native(OTHER_K, "n");
        let creation = native_entity(OTHER_K, "n", &hash_of(&second), &["b/*"]);
        let refused = write(&mut owner, &[creation], &[second], &[], &[])
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("holds no valid list"),
            "{value}: {refused}"
        );
        assert_eq!(snapshot(&mut owner).await, before);
    }
}

/// A column that is not a blob gives no text.
#[test]
fn only_a_blob_column_gives_text() {
    assert_eq!(
        blob_text(Some(&Value::Blob(b"a".to_vec()))).as_deref(),
        Some("a")
    );
    assert_eq!(blob_text(Some(&Value::Null)), None);
    assert_eq!(blob_text(None), None);
}

/// The write refuses a native compartment with a pattern that matches a tracked path
/// that a pattern of another compartment matches, and changes nothing.
///
/// A second `compartment new` beside the first meets this case.
#[tokio::test]
async fn the_write_refuses_a_tracked_path_that_two_compartments_claim() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let root = temp.path().join("root");
    std::fs::create_dir_all(root.join("notes")).unwrap();
    std::fs::write(root.join("notes/plan.md"), b"plan\n").unwrap();
    let root = root.canonicalize().unwrap();
    let view = owner
        .register_checkout("work", &root, limits().admission)
        .await
        .unwrap();
    owner
        .add_paths(
            "work",
            &["notes/plan.md"],
            &crate::storage::AddOptions::default(),
            &view,
            limits().admission,
            crate::storage::TrackingLimits {
                paths: 16,
                path_bytes: 4096,
                components: 16,
                retained_bytes: 1 << 20,
                io_buffer_bytes: 1024,
            },
        )
        .await
        .unwrap();
    let first = native(K, "m");
    let creation = native_entity(K, "m", &hash_of(&first), &["notes/*"]);
    write(&mut owner, &[creation], &[first], &[], &[])
        .await
        .unwrap();
    let before = snapshot(&mut owner).await;
    let second = native(OTHER_K, "n");
    let creation = native_entity(OTHER_K, "n", &hash_of(&second), &["*.md"]);
    let refused = write(&mut owner, &[creation], &[second], &[], &[])
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains(
            "the path notes/plan.md matches the pattern \"notes/*\" of the compartment proj-m and the pattern \"*.md\" of the compartment proj-n"
        ),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    // A pattern that meets no tracked path of the first compartment is written.
    let second = native(OTHER_K, "n");
    let creation = native_entity(OTHER_K, "n", &hash_of(&second), &["*.txt"]);
    write(&mut owner, &[creation], &[second], &[], &[])
        .await
        .unwrap();
}

/// The replay of a ticket change refuses a change of a task or a project, of a ticket that
/// holds no patterns, of another ticket, one in a form that this build does not write, and
/// one that does not follow the newest artifact of its ticket. It applies a change that
/// Gossil writes.
#[tokio::test]
async fn the_replay_refuses_each_change_that_gossil_does_not_write() {
    use super::super::issue_ticket::{Stored, derive_change};
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let record = native(K, "m");
    let creation = native_entity(K, "m", &hash_of(&record), &["a/*"]);
    write(&mut owner, &[creation], &[record], &[], &[])
        .await
        .unwrap();
    write(&mut owner, &[entity(OTHER_K, "n", None)], &[], &[], &[])
        .await
        .unwrap();
    let l = limits();
    let mut budget = Budget::new(l.admission.content).unwrap();
    let mut parse = ParseWork::new(l.admission.parser).unwrap();
    let mut tx = owner.store.begin_write().await.unwrap();
    let mut proven = Vec::new();
    for k in [K, OTHER_K, PROJECT_K] {
        let (creation, _) = tx
            .prove_ticket(&owner.principal, k, l.admission, &mut budget, &mut parse)
            .await
            .unwrap();
        proven.push(creation);
    }
    let [mut compartment, mut plain, mut project] = <[Creation; 3]>::try_from(proven).ok().unwrap();
    assert!(project.artifact().is_none());
    let artifact = compartment.artifact().unwrap().clone();
    let later = NativeDate::parse(b"2026-11-19T12:00:00Z").unwrap();
    let change = |k: &str, date: NativeDate| {
        crate::gest_ticket::compartment_paths_change_bytes(
            &artifact,
            &["b/*".to_owned()],
            k.as_bytes(),
            b"agent",
            date,
            65_536,
        )
        .unwrap()
    };
    let stored = || Stored {
        rid: 0,
        hash: String::new(),
        receipt: 0,
    };
    // The same list in another JSON form, with its own Z card.
    let good = change(K, later);
    let body = String::from_utf8(good[..good.len() - 35].to_vec()).unwrap();
    let spaced = body.replace("J updated_at", "J title x\nJ updated_at");
    assert_ne!(spaced, body);
    let spaced = format!(
        "{spaced}Z {}\n",
        to_hex(&crate::artifact_checksum::md5(spaced.as_bytes()))
    );
    for (case, bytes, creation) in [
        ("a project", good.clone(), &mut project),
        ("a ticket with no patterns", good.clone(), &mut plain),
    ] {
        let refused =
            derive_change(&mut tx, &bytes, stored(), creation, &mut parse, &mut budget).await;
        assert!(refused.is_err(), "{case}");
    }
    for (case, bytes) in [
        ("another ticket", change(OTHER_K, later)),
        ("another form", spaced.into_bytes()),
        ("the date of the creation", change(K, date())),
    ] {
        let refused = derive_change(
            &mut tx,
            &bytes,
            stored(),
            &mut compartment,
            &mut parse,
            &mut budget,
        )
        .await;
        assert!(refused.is_err(), "{case}");
    }
    derive_change(
        &mut tx,
        &good,
        stored(),
        &mut compartment,
        &mut parse,
        &mut budget,
    )
    .await
    .unwrap();
    assert_eq!(compartment.paths().unwrap(), ["b/*"]);
    tx.rollback().await.unwrap();
}

/// An edit through the library writes a change that the proof admits. The registry read
/// refuses two artifacts of one ticket that share a receive record, and the edit refuses
/// an unknown name.
#[tokio::test]
async fn an_edit_has_its_own_receive_record() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let record = native(K, "m");
    let creation = native_entity(K, "m", &hash_of(&record), &["a/*"]);
    write(&mut owner, &[creation], &[record], &[], &[])
        .await
        .unwrap();
    let add = ["b/*".to_owned()];
    let edit = |name| crate::storage::PathsEdit {
        name,
        change: crate::storage::PathsChange::Patch {
            add: &add,
            remove: &[],
        },
        date: date(),
        user: "agent",
        files: &[],
    };
    let unknown = owner.edit_compartment_paths(edit("ghost"), limits()).await;
    assert!(
        unknown
            .unwrap_err()
            .to_string()
            .contains("no native compartment is named ghost")
    );
    let written = owner
        .edit_compartment_paths(edit("proj-m"), limits())
        .await
        .unwrap();
    assert!(
        matches!(written, crate::storage::PathsEdited::Written { .. }),
        "{written:?}"
    );
    owner.verify(limits().admission).await.unwrap();
    tamper(
        &mut owner,
        &format!("UPDATE blob SET rcvid=(SELECT rcvid FROM blob WHERE rid=(SELECT min(x.rid) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='tkt-{K}')) WHERE rid=(SELECT max(x.rid) FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='tkt-{K}')"),
    )
    .await;
    assert!(owner.compartments(limits().admission).await.is_err());
}

/// Give a source of a logical change.
fn source(backend: Backend, repository_id: &str) -> Source {
    Source {
        backend,
        repository_id: repository_id.into(),
    }
}

/// Give the entity ID of the plain fixture entity `q` on `OTHER_K`.
fn q_id() -> EntityId {
    EntityId {
        key: "q".repeat(32),
        repository_id: HOST.into(),
        ticket_uuid: OTHER_K.into(),
    }
}

/// Give a state of one ticket that names one artifact.
fn state_of(id: &EntityId, name: &str) -> EntityState {
    EntityState {
        repository_id: id.repository_id.clone(),
        key: id.key.clone(),
        ticket_uuid: id.ticket_uuid.clone(),
        contributor_ids: vec![name.into()],
        alias_groups: vec![vec![name.into()]],
        scope: Scope::Combined,
    }
}

/// Give a logical change of the plain entity `q`, whose creation has the native name
/// `creation`.
fn change_of(creation: &str, source: Source) -> LogicalChange {
    LogicalChange {
        change_id: q_id(),
        entity_state: state_of(&q_id(), creation),
        source_repository: Some(source),
        planned_base: None,
        supersedes: vec![],
    }
}

/// Give a planned_for link of the change `q` to the task `t`, which no ticket holds.
fn link_of(declaration: RecordRef) -> PlannedForLink {
    let task = EntityId {
        key: "t".repeat(32),
        repository_id: HOST.into(),
        ticket_uuid: "00000000000000000000000000000000000000c5".into(),
    };
    PlannedForLink {
        change_id: q_id(),
        relation_id: "r".repeat(32),
        issue_state: state_of(&task, &"a".repeat(64)),
        issue: task,
        declaration,
        active: true,
        supersedes: vec![],
    }
}

/// Give a point of a change, with a version that no change holds.
fn point_of(id: EntityId) -> Record {
    Record::ChangePoint(crate::change_record::ChangePoint {
        change_id: id,
        relation_id: "s".repeat(32),
        members: vec![crate::change_record::Member::Version(RecordRef {
            carrier: "a".repeat(64),
            payload: "b".repeat(64),
        })],
        active: true,
        supersedes: vec![],
    })
}

/// Give the native name of the creation of the plain entity `q`.
fn q_creation() -> (Vec<u8>, String) {
    let bytes = entity(OTHER_K, "q", None);
    let mut budget = Budget::new(limits().admission.content).unwrap();
    let name = native_name(&bytes, &mut budget).unwrap();
    (bytes, name)
}

/// The full proof refuses a second declaration of one change, a change whose Git source
/// no entry declares, and a point of an entity that is no change.
#[tokio::test]
async fn the_proof_refuses_a_second_declaration_an_undeclared_source_and_a_point() {
    let (bytes, name) = q_creation();
    let q = "q".repeat(32);
    let m = "m".repeat(32);
    type Forged<'a> = Vec<(Record, &'a str, &'a str)>;
    let cases: [(&str, Forged<'_>, &str); 3] = [
        (
            "a second declaration",
            vec![
                (
                    Record::LogicalChange(change_of(&name, source(Backend::Native, HOST))),
                    OTHER_K,
                    &q,
                ),
                (
                    Record::LogicalChange(change_of(&name, source(Backend::Git, &m))),
                    OTHER_K,
                    &q,
                ),
            ],
            "has two declarations",
        ),
        (
            "an undeclared Git source",
            vec![(
                Record::LogicalChange(change_of(&name, source(Backend::Git, &"z".repeat(32)))),
                OTHER_K,
                &q,
            )],
            "which no registry entry declares",
        ),
        (
            "a point",
            vec![(
                point_of(EntityId {
                    key: m.clone(),
                    repository_id: HOST.into(),
                    ticket_uuid: K.into(),
                }),
                K,
                &m,
            )],
            "a change_point of the change mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm comes before the declaration of its change",
        ),
    ];
    for (case, records, expected) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        add(&mut owner, K, "m", ANCHOR).await.unwrap();
        write(&mut owner, std::slice::from_ref(&bytes), &[], &[], &[])
            .await
            .unwrap();
        for (seconds, (record, k, key)) in (1..).zip(&records) {
            forge_at(&mut owner, record, k, key, seconds).await;
        }
        let refused = owner.verify(limits().admission).await.unwrap_err();
        assert!(refused.to_string().contains(expected), "{case}: {refused}");
    }
}

/// The write refuses a record that is not valid, two declarations of one change, a link to
/// a task that the repository lacks, a point of a change with no declaration and an empty
/// user, and writes nothing.
#[tokio::test]
async fn the_write_refuses_each_bad_change_record() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let before = snapshot(&mut owner).await;
    let (bytes, name) = q_creation();
    let native = Record::LogicalChange(change_of(&name, source(Backend::Native, HOST)));
    let git = Record::LogicalChange(change_of(&name, source(Backend::Git, &"m".repeat(32))));
    let mut bad = change_of(&name, source(Backend::Native, HOST));
    bad.change_id.key = "BAD".into();
    let hash = hash_of(&native);
    let carrier = carrier_bytes(
        RecordKind::LogicalChange,
        &hash,
        OTHER_K,
        next_carrier_date(date(), date()).unwrap(),
        "agent",
    )
    .unwrap();
    let link = Record::PlannedFor(link_of(RecordRef {
        carrier: carrier_hash(&carrier),
        payload: hash,
    }));
    let point = point_of(q_id());
    for (records, user, expected) in [
        (
            vec![Record::LogicalChange(bad)],
            "agent",
            "the record is not valid",
        ),
        (vec![native.clone(), git], "agent", "gets two declarations"),
        (
            vec![native.clone(), link],
            "agent",
            "which this repository does not hold",
        ),
        (
            vec![point],
            "agent",
            "comes before the declaration of its change",
        ),
        (vec![native], "", "user is empty"),
    ] {
        let refused = owner
            .write_private_records(
                PrivateRecordWrite {
                    entities: std::slice::from_ref(&bytes),
                    records: &records,
                    date: date(),
                    user,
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

/// The D card of a carrier follows the newest artifact of its K, and none follows the
/// last date.
#[test]
fn the_date_of_a_carrier_follows_the_newest_artifact() {
    let next = next_carrier_date(date(), date()).unwrap();
    assert_eq!(next.epoch_nanos(), date().epoch_nanos() + 1);
    let later = NativeDate::from_epoch_nanos(date().epoch_nanos() + 5).unwrap();
    assert_eq!(next_carrier_date(later, date()).unwrap(), later);
    let last = NativeDate::from_epoch_nanos(253_402_300_800_000_000_000 - 1).unwrap();
    assert!(next_carrier_date(date(), last).is_err());
}

/// Each rule of a state, a declaration and a link refuses what it names.
#[test]
fn the_rules_of_a_change_refuse_each_broken_fact() {
    let creation = "c".repeat(64);
    let artifacts = vec![(5, creation.clone())];
    let q = "q".repeat(32);
    let ticket = TicketFacts {
        key: &q,
        ticket: OTHER_K,
        host: HOST,
        artifacts: &artifacts,
        before: Some(9),
    };
    let message = |result: Result<(), StorageError>| result.unwrap_err().to_string();
    let good = state_of(&q_id(), &creation);
    check_state(&good, &artifacts, Some(9), "entity_state").unwrap();
    let shared = EntityState {
        scope: Scope::Shared,
        ..good.clone()
    };
    let other = "d".repeat(64);
    let foreign = EntityState {
        contributor_ids: vec![creation.clone(), other.clone()],
        alias_groups: vec![vec![creation.clone()], vec![other.clone()]],
        ..good.clone()
    };
    let grouped = EntityState {
        contributor_ids: vec![creation.clone(), other.clone()],
        alias_groups: vec![vec![creation.clone(), other.clone()]],
        ..good.clone()
    };
    let held = [(5, creation.clone()), (6, other.clone())];
    for (state, artifacts, before, expected) in [
        (&shared, &artifacts[..], Some(9), "has the scope shared"),
        (&good, &[][..], Some(9), "does not hold"),
        (
            &state_of(&q_id(), &other),
            &held[..],
            Some(9),
            "leaves out the creation",
        ),
        (
            &foreign,
            &artifacts[..],
            Some(9),
            "which is no artifact of its ticket",
        ),
        (
            &foreign,
            &held[..],
            Some(6),
            "which is no artifact of its ticket",
        ),
        (
            &grouped,
            &held[..],
            Some(9),
            "alias group of more than one name",
        ),
    ] {
        let refused = message(check_state(state, artifacts, before, "entity_state"));
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
    let git = BTreeSet::from(["m".repeat(32)]);
    let change = change_of(&creation, source(Backend::Native, HOST));
    assert_eq!(
        check_change(&change, &ticket, false, &git).unwrap(),
        source(Backend::Native, HOST)
    );
    let mut moved = change.clone();
    moved.change_id.key = "p".repeat(32);
    let based = LogicalChange {
        supersedes: vec![RecordRef {
            carrier: "a".repeat(64),
            payload: "b".repeat(64),
        }],
        ..change.clone()
    };
    for (change, registry, expected) in [
        (&moved, false, "names another entity or repository"),
        (&change, true, "cannot also be a logical change"),
        (
            &change_of(&creation, source(Backend::Git, &"z".repeat(32))),
            false,
            "names no source of this repository",
        ),
        (
            &change_of(&creation, source(Backend::Native, &"f".repeat(40))),
            false,
            "names no source of this repository",
        ),
        (
            &LogicalChange {
                source_repository: None,
                ..change.clone()
            },
            false,
            "names no source of this repository",
        ),
        (&based, false, "or replaces a declaration"),
    ] {
        let refused = check_change(change, &ticket, registry, &git)
            .unwrap_err()
            .to_string();
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
    let declaration = RecordRef {
        carrier: "a".repeat(64),
        payload: "b".repeat(64),
    };
    let task_name = "e".repeat(64);
    let task_artifacts = vec![(4, task_name.clone())];
    let mut link = link_of(declaration.clone());
    link.issue_state = state_of(&link.issue, &task_name);
    let task = Some(("t".repeat(32), task_artifacts));
    let task = task
        .as_ref()
        .map(|(key, artifacts)| (key.as_str(), &artifacts[..]));
    check_link(&link, &ticket, Some(&declaration), task).unwrap();
    let mut moved = link.clone();
    moved.change_id.key = "p".repeat(32);
    let other_declaration = RecordRef {
        carrier: "c".repeat(64),
        payload: "b".repeat(64),
    };
    let inactive = PlannedForLink {
        active: false,
        ..link.clone()
    };
    for (link, declaration, task, expected) in [
        (
            &moved,
            Some(&declaration),
            task,
            "names another entity or repository",
        ),
        (
            &link,
            Some(&other_declaration),
            task,
            "names no declaration",
        ),
        (&link, None, task, "names no declaration"),
        (
            &link,
            Some(&declaration),
            None,
            "which this repository does not hold",
        ),
        (
            &inactive,
            Some(&declaration),
            task,
            "is withdrawn or replaces a link",
        ),
    ] {
        let refused = message(check_link(link, &ticket, declaration, task));
        assert!(refused.contains(expected), "{expected}: {refused}");
    }
}

/// The facts of the entries give the object format of each Git entry, SHA1 when the row
/// names no other, and the ID of each native compartment.
#[test]
fn the_entry_facts_give_each_format_and_each_native_id() {
    use crate::change_record::ObjectFormat;
    let row = |id: &str, backend: &str, format: Option<&str>| {
        let mut row = vec![Value::Null; 7];
        row[1] = Value::Text(id.into());
        row[5] = Value::Text(backend.into());
        row[6] = format.map_or(Value::Null, |format| Value::Text(format.into()));
        row
    };
    let rows = [
        row("g1", "git", Some("sha256")),
        row("g2", "git", Some("sha1")),
        row("n1", "native", None),
    ];
    let (formats, natives) = super::entry_facts(rows.iter());
    assert_eq!(formats.get("g1"), Some(&ObjectFormat::Sha256));
    assert_eq!(formats.get("g2"), Some(&ObjectFormat::Sha1));
    assert_eq!(
        natives.into_iter().collect::<Vec<_>>(),
        vec!["n1".to_owned()]
    );
}

/// The replay admits a description change only on an artifact with no declaration and no
/// patterns, with only the fields that Gossil writes. It refuses that change on a Git
/// registry entry, which has a declaration. It also refuses a change that sets one more field.
#[tokio::test]
async fn the_replay_refuses_a_description_change_that_gossil_does_not_write() {
    use super::super::issue_ticket::{Stored, derive_change};
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let record = declaration(K, "m", ANCHOR);
    let creation = entity(K, "m", Some(&hash_of(&record)));
    write(&mut owner, &[creation], &[record], &[], &[])
        .await
        .unwrap();
    write(&mut owner, &[entity(OTHER_K, "n", None)], &[], &[], &[])
        .await
        .unwrap();
    let l = limits();
    let mut budget = Budget::new(l.admission.content).unwrap();
    let mut parse = ParseWork::new(l.admission.parser).unwrap();
    let mut tx = owner.store.begin_write().await.unwrap();
    let mut proven = Vec::new();
    for k in [K, OTHER_K] {
        let (creation, _) = tx
            .prove_ticket(&owner.principal, k, l.admission, &mut budget, &mut parse)
            .await
            .unwrap();
        proven.push(creation);
    }
    let [mut registry, mut plain] = <[Creation; 2]>::try_from(proven).ok().unwrap();
    let later = NativeDate::parse(b"2026-11-19T12:00:00Z").unwrap();
    let described = |creation: &Creation, k: &str| {
        let mut artifact = creation.artifact().unwrap().clone();
        artifact.title = "Parse".into();
        crate::gest_ticket::change_description_bytes(
            &artifact,
            crate::gest_ticket::DescriptionFields {
                title: true,
                body: false,
            },
            k.as_bytes(),
            b"agent",
            later,
            65_536,
        )
        .unwrap()
    };
    let stored = || Stored {
        rid: 0,
        hash: String::new(),
        receipt: 0,
    };
    let refused = derive_change(
        &mut tx,
        &described(&registry, K),
        stored(),
        &mut registry,
        &mut parse,
        &mut budget,
    )
    .await;
    assert!(refused.is_err(), "a registry entry");
    // The same change with one more J field, and its own Z card.
    let good = described(&plain, OTHER_K);
    let body = String::from_utf8(good[..good.len() - 35].to_vec()).unwrap();
    let wider = body.replace("J title", "J status x\nJ title");
    assert_ne!(wider, body);
    let wider = format!(
        "{wider}Z {}\n",
        to_hex(&crate::artifact_checksum::md5(wider.as_bytes()))
    );
    let refused = derive_change(
        &mut tx,
        wider.as_bytes(),
        stored(),
        &mut plain,
        &mut parse,
        &mut budget,
    )
    .await;
    assert!(refused.is_err(), "one more field");
    derive_change(
        &mut tx,
        &good,
        stored(),
        &mut plain,
        &mut parse,
        &mut budget,
    )
    .await
    .unwrap();
    assert_eq!(plain.artifact().unwrap().title, "Parse");
    tx.rollback().await.unwrap();
}

/// Ask for a location with no default.
fn locate_request(location: &SourceLocation, replace: bool) -> crate::storage::SourceLocate<'_> {
    crate::storage::SourceLocate {
        location,
        replace,
        default: None,
    }
}

/// The write of a location checks again in its transaction what the command line checked,
/// so a row that changed since the read is refused, and a move to a root that is not UTF-8
/// clears the default that named the old root.
#[tokio::test]
async fn locate_and_forget_check_again_in_the_transaction() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let entry = "m".repeat(32);
    let held = "m".repeat(32);
    let at = |root: &[u8], id: &str| SourceLocation {
        location_id: id.to_owned(),
        registry_id: entry.clone(),
        root_path_hex: to_hex(root),
        common_dir_hex: to_hex(b"/src/m/.git"),
        device: "53".into(),
        inode: "1234".into(),
    };

    // A replace of a location that the entry lacks.
    let row = at(b"/src/n", &"n".repeat(32));
    let refused = owner
        .locate_source(locate_request(&row, true), limits().admission)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("has no location"), "{refused}");
    // A second location, then a replace of the first onto the root of the second.
    let second = at(b"/src/n", &"n".repeat(32));
    owner
        .locate_source(locate_request(&second, false), limits().admission)
        .await
        .unwrap();
    let onto = at(b"/src/n", &held);
    let refused = owner
        .locate_source(locate_request(&onto, true), limits().admission)
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("another location already holds"),
        "{refused}"
    );
    // A new location at a held root with other facts.
    let other = SourceLocation {
        inode: "99".into(),
        ..at(b"/src/n", &"o".repeat(32))
    };
    let refused = owner
        .locate_source(locate_request(&other, false), limits().admission)
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("already holds that root"),
        "{refused}"
    );
    // A replace with the same facts writes nothing.
    let same = at(b"/src/m", &held);
    let done = owner
        .locate_source(locate_request(&same, true), limits().admission)
        .await
        .unwrap();
    assert!(!done.written);
    // A replace of the default onto a root that is not UTF-8 clears the default.
    let odd = at(b"/src/\xff", &held);
    let done = owner
        .locate_source(locate_request(&odd, true), limits().admission)
        .await
        .unwrap();
    assert_eq!(done.default_moved, Some(false));
    let entries = owner.source_entries(limits().admission).await.unwrap();
    let mine = entries.iter().find(|e| e.registry_id == entry).unwrap();
    assert_eq!(mine.default_path, None);
    owner.verify(limits().admission).await.unwrap();
    // A forget of a location that the entry lacks.
    let refused = owner
        .forget_location(&entry, &"p".repeat(32), limits().admission)
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("has no location"), "{refused}");
}

/// `publish_source` refuses an ID of no Git entry and writes nothing. A stale config row of
/// the label of the entry, which no command writes, gets the value of the published entry,
/// and `verify` admits the result.
#[tokio::test]
async fn publish_source_refuses_an_unknown_id_and_replaces_a_stale_config_row() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    add(&mut owner, K, "m", ANCHOR).await.unwrap();
    let before = snapshot(&mut owner).await;
    let refused = owner
        .publish_source(&"k".repeat(32), false, limits().admission)
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("no registry entry of a Git repository has the ID"),
        "{refused}"
    );
    assert_eq!(snapshot(&mut owner).await, before);
    tamper(
        &mut owner,
        "INSERT INTO config(name,value,mtime) VALUES('gossil-compartment:proj-m','stale',0)",
    )
    .await;
    let done = owner
        .publish_source(&"m".repeat(32), false, limits().admission)
        .await
        .unwrap();
    assert!(!done.already);
    assert_eq!(done.artifacts.len(), 3);
    owner.verify(limits().admission).await.unwrap();
    let entries = owner.source_entries(limits().admission).await.unwrap();
    assert!(entries[0].shared);
}
