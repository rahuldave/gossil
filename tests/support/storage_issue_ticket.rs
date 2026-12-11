//! Hold the unit controls of the issue ticket writer and reader that need the owner's
//! private state. They cover the GEST-T08 failure injection before commit and the
//! refusal by admission of each changed row.
use super::*;
use crate::storage::{InitializeOptions, IssueMatch, Limits};

/// The count of issues must fit its ceiling, each issue row must have its shape, and a
/// difference waits unless the transaction latched a failure.
#[test]
fn the_page_of_issues_refuses_what_it_cannot_read() {
    within_count(2, 2).unwrap();
    for (total, n) in [(3, 2), (-1, 2)] {
        assert_eq!(
            within_count(total, n).unwrap_err().operation,
            "recording SQL count limit"
        );
    }
    let row = [
        Value::Integer(5),
        Value::Text("hash".into()),
        Value::Integer(2),
        Value::Integer(13),
        Value::Text("tkt-x".into()),
    ];
    assert_eq!(issue_row(&row).unwrap().0, &5);
    let mut wrong = row.to_vec();
    wrong[2] = Value::Null;
    assert_eq!(issue_row(&wrong).unwrap_err().operation, DIFFERS);
    assert!(settle_difference(false, Ok(true), "m").unwrap().is_none());
    let differs = settle_difference(false, Ok(false), "m").unwrap().unwrap();
    assert_eq!(differs.operation, "m");
    let held = settle_difference(false, Err(StorageError::state("ceiling")), "m");
    assert_eq!(held.unwrap().unwrap().operation, "ceiling");
    let latched = settle_difference(true, Err(StorageError::state("latched")), "m");
    assert_eq!(latched.unwrap_err().operation, "latched");
}

/// The `tkt_id` of an issue is that of its one ticket row, of any value. No row, two
/// rows or a key that is not an integer gives none.
#[test]
fn the_ticket_key_is_that_of_the_one_row() {
    let columns = ["tkt_id".to_owned(), "tkt_uuid".to_owned()];
    let row = |key: Value| vec![key, Value::Text("k".into())];
    assert_eq!(
        ticket_key(&columns, &[row(Value::Integer(7))]),
        Some(Value::Integer(7))
    );
    assert_eq!(ticket_key(&columns, &[]), None);
    let two = [row(Value::Integer(1)), row(Value::Integer(2))];
    assert_eq!(ticket_key(&columns, &two), None);
    assert_eq!(ticket_key(&columns, &[row(Value::Text("1".into()))]), None);
    assert_eq!(
        ticket_key(&["tkt_uuid".to_owned()], &[row(Value::Integer(1))]),
        None
    );
}

/// The date of a ticket event may differ from replay by less than a millisecond, as
/// Fossil's `ticket_rebuild` writes it. Each other column, and a farther date, must be
/// equal.
#[test]
fn a_ticket_event_admits_the_date_of_fossil() {
    let julian = 2_461_382.431_399_95;
    let expected = vec![
        Value::Text("t".into()),
        Value::Real(julian),
        Value::Integer(10),
        Value::Text("c".into()),
    ];
    assert!(event_matches(&expected, &expected));
    let mut fossil = expected.clone();
    fossil[1] = Value::Real(julian + 4.7e-10);
    assert!(event_matches(&fossil, &expected));
    let mut far = expected.clone();
    far[1] = Value::Real(julian + 2.0e-8);
    assert!(!event_matches(&far, &expected));
    let mut other = fossil.clone();
    other[3] = Value::Text("d".into());
    assert!(!event_matches(&other, &expected));
    let mut text = expected.clone();
    text[1] = Value::Text(julian.to_string());
    assert!(!event_matches(&text, &expected));
    assert!(!event_matches(&expected[..3], &expected));
    assert!(same_date(
        &Value::Integer(2_461_000),
        &Value::Integer(2_461_000)
    ));
    assert!(!same_date(&Value::Real(1.0), &Value::Null));
}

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

/// The K card of the fixture task.
const K: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

/// The K card of a second fixture task.
const OTHER_K: &str = "ffffffffffffffffffffffffffffffffffffffff";

/// The K card of the fixture project.
const PROJECT_K: &str = "0000000000000000000000000000000000000001";

/// The K card of a second fixture project.
const P_K: &str = "0000000000000000000000000000000000000003";

/// Emit the creation artifact of a fixture project.
/// # Arguments
/// * `k` - The K card.
/// * `letter` - The letter that the 32 letters of the Gest ID repeat.
/// # Returns
/// The artifact bytes.
fn project_for(k: &str, letter: &str) -> Vec<u8> {
    use serde_json::json;
    let project = crate::gest_project_values::project_from_values(
        crate::gest_project_values::ProjectValueInputs {
            gest_id: json!(letter.repeat(32)),
            archived_at: json!(null),
            created_at: json!("2026-11-18T12:00:00Z"),
            updated_at: json!("2026-11-18T12:00:00Z"),
        },
    )
    .unwrap();
    let date = NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
    crate::gest_ticket::project_creation_bytes(&project, k.as_bytes(), b"agent", date, 65_536)
        .unwrap()
}

/// Copy the rows that one query selects from one repository into the same table of another.
/// # Arguments
/// * `from` - The owner whose rows are read.
/// * `to` - The owner whose table gets the rows.
/// * `table` - The fixed table name.
/// * `filter` - The fixed WHERE clause.
async fn copy_rows(
    from: &mut LocalOwnerRepository,
    to: &mut LocalOwnerRepository,
    table: &str,
    filter: &str,
) {
    let mut tx = from.store.begin_write().await.unwrap();
    let rows = tx
        .query(&format!("SELECT * FROM {table} WHERE {filter}"))
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(!rows.is_empty(), "{table}");
    let mut tx = to.store.begin_write().await.unwrap();
    for row in rows {
        let marks = vec!["?"; row.len()].join(",");
        // The bound writer takes fixed SQL, so the fixture leaks each small statement.
        let sql: &'static str = Box::leak(format!("INSERT INTO {table} VALUES({marks})").into());
        tx.execute_bound(sql, row).await.unwrap();
    }
    tx.commit().await.unwrap();
}

/// Emit the creation artifact of the fixture task.
/// # Returns
/// The artifact bytes.
fn artifact() -> Vec<u8> {
    artifact_for(K, "m")
}

/// Emit the creation artifact of a fixture task with its own ticket and Gest IDs.
/// # Arguments
/// * `k` - The K card.
/// * `letter` - The letter that the 32 letters of the Gest ID repeat.
/// # Returns
/// The artifact bytes.
fn artifact_for(k: &str, letter: &str) -> Vec<u8> {
    use serde_json::json;
    let task = task_from_values(TaskValueInputs {
        gest_id: json!(letter.repeat(32)),
        project_id: json!("k".repeat(32)),
        title: json!("Task"),
        priority: json!(1),
        status: json!("open"),
        description: json!(""),
        assigned_to: json!(null),
        metadata: json!({}),
        resolved_at: json!(null),
        created_at: json!("2026-11-18T12:00:00Z"),
        updated_at: json!("2026-11-18T12:00:00Z"),
    })
    .unwrap();
    let date = NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
    crate::task_ticket::task_creation_bytes(&task, k.as_bytes(), b"agent", date, 65_536).unwrap()
}

/// Create a new catalog 9 repository through the product initializer.
/// # Arguments
/// * `path` - The absent repository file.
/// # Returns
/// The admitted owner.
async fn repository(path: &std::path::Path) -> LocalOwnerRepository {
    let b = limits().admission;
    LocalOwnerRepository::initialize(
        path,
        InitializeOptions {
            repository_id: "0123456789abcdef0123456789abcdef01234567",
            owner_id: "owner",
            date: "2026-11-20T00:00:00",
            user: b"Owner",
            password: "secret",
            sha1: false,
            content_limits: b.content,
            parse_limits: b.parser,
        },
    )
    .await
    .unwrap()
}

/// Write the project of the fixture tasks, then the fixture task, through the writer.
/// # Arguments
/// * `owner` - The admitted owner of an empty repository.
async fn create_both(owner: &mut LocalOwnerRepository) {
    create_with(owner, &project_for(PROJECT_K, "k"), limits())
        .await
        .unwrap();
    create(owner).await.unwrap();
}

/// Write the fixture task through the writer.
/// # Arguments
/// * `owner` - The admitted owner.
/// # Returns
/// The writer's result.
async fn create(owner: &mut LocalOwnerRepository) -> Result<IssueTicket, StorageError> {
    create_with(owner, &artifact(), limits()).await
}

/// Write one artifact through the writer with explicit limits.
/// # Arguments
/// * `owner` - The admitted owner.
/// * `bytes` - The creation artifact.
/// * `limits` - The ceilings of the call.
/// # Returns
/// The writer's result.
async fn create_with(
    owner: &mut LocalOwnerRepository,
    bytes: &[u8],
    limits: IssueLimits,
) -> Result<IssueTicket, StorageError> {
    owner
        .create_private_issue(PrivateIssueRequest { artifact: bytes }, limits)
        .await
}

/// Read every table through the owner's own connection.
/// # Arguments
/// * `owner` - An owner with no open transaction.
/// # Returns
/// Each table name with its rows, sorted.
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

/// Prove one issue in a transaction that is rolled back, without the admission of open.
/// # Arguments
/// * `owner` - The repository.
/// * `ticket_id` - The K card of the issue.
/// # Returns
/// The ticket, or the refusal of the proof.
async fn prove(
    owner: &mut LocalOwnerRepository,
    ticket_id: &str,
) -> Result<IssueTicket, StorageError> {
    let limits = limits().admission;
    let mut budget = Budget::new(limits.content).unwrap();
    let mut parse = ParseWork::per_artifact(limits.parser).unwrap();
    let mut tx = owner.store.begin_write().await.unwrap();
    let result = tx
        .prove_issue(&owner.principal, ticket_id, limits, &mut budget, &mut parse)
        .await;
    tx.rollback().await.unwrap();
    result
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

/// Read the bytes of the repository file and its write-ahead log.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// The bytes of both files. An absent log reads as empty.
fn file_bytes(path: &std::path::Path) -> (Vec<u8>, Vec<u8>) {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    (
        std::fs::read(path).unwrap(),
        std::fs::read(wal).unwrap_or_default(),
    )
}

#[tokio::test]
/// GEST-T08: a failure injected after each write step, up to the last step before
/// COMMIT, leaves every table and every byte of the repository files unchanged. The
/// same owner then still reads the ticket that it stored before, and takes the write.
async fn a_failure_before_commit_leaves_every_byte_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("repo");
    let mut owner = repository(&path).await;
    create_both(&mut owner).await;
    let second = artifact_for(OTHER_K, "n");
    for phase in [
        IssuePhase::Receipt,
        IssuePhase::Content,
        IssuePhase::Tag,
        IssuePhase::Ticket,
        IssuePhase::Event,
        IssuePhase::Typed,
        IssuePhase::Admission,
    ] {
        let tables = snapshot(&mut owner).await;
        let files = file_bytes(&path);
        ISSUE_FAILURE.with(|selected| selected.set(Some(phase)));
        let error = create_with(&mut owner, &second, limits())
            .await
            .unwrap_err();
        ISSUE_FAILURE.with(|selected| selected.set(None));
        assert_eq!(
            error.to_string(),
            "injected issue ticket failure",
            "{phase:?}"
        );
        assert_eq!(file_bytes(&path), files, "{phase:?}");
        assert_eq!(snapshot(&mut owner).await, tables, "{phase:?}");
        let read = owner.read_private_issue(K, limits()).await;
        assert_eq!(read.unwrap().ticket_id, K, "{phase:?}");
    }
    let stored = create_with(&mut owner, &second, limits()).await.unwrap();
    assert_eq!(stored.ticket_id, OTHER_K);
    let read = owner.read_private_issue(OTHER_K, limits()).await.unwrap();
    assert_eq!(read, stored);
}

#[tokio::test]
/// A ceiling of the call that the work exceeds refuses the write or the read, leaves
/// every table unchanged, and leaves the owner able to read and write afterwards.
async fn an_exhausted_ceiling_refuses_without_effect() {
    let tight = |change: fn(&mut IssueLimits)| {
        let mut limits = limits();
        change(&mut limits);
        limits
    };
    // The reader uses no SQL ceiling, so only the admission ceilings refuse it.
    let cases: [(&str, IssueLimits, bool); 6] = [
        ("one SQL row", tight(|l| l.sql_rows = 1), false),
        (
            "SQL rows that end after the first inserts",
            tight(|l| l.sql_rows = 60),
            false,
        ),
        ("one SQL byte", tight(|l| l.sql_bytes = 1), false),
        (
            "a small content limit",
            tight(|l| l.admission.content.max_stored_bytes = 64),
            true,
        ),
        (
            "a small decoded total",
            tight(|l| l.admission.content.max_total_decoded_bytes = 64),
            true,
        ),
        (
            "a small parser input",
            tight(|l| l.admission.parser.input_bytes = 64),
            true,
        ),
    ];
    let second = artifact_for(OTHER_K, "n");
    for (case, tight, refuses_read) in cases {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        create_both(&mut owner).await;
        let before = snapshot(&mut owner).await;
        assert!(
            create_with(&mut owner, &second, tight).await.is_err(),
            "{case}"
        );
        assert_eq!(snapshot(&mut owner).await, before, "{case}");
        assert_eq!(
            owner.read_private_issue(K, tight).await.is_err(),
            refuses_read,
            "{case}"
        );
        assert_eq!(snapshot(&mut owner).await, before, "{case}");
        assert_eq!(
            owner
                .read_private_issue(K, limits())
                .await
                .unwrap()
                .ticket_id,
            K,
            "{case}"
        );
        assert_eq!(
            create_with(&mut owner, &second, limits())
                .await
                .unwrap()
                .ticket_id,
            OTHER_K,
            "{case}"
        );
    }
}

/// The words that stand for the refusal of a public attachment on a private ticket,
/// which names the hash of the attachment.
const ATTACHED: &str = "a public attachment on a private ticket";

/// Give [`ATTACHED`] for the refusal of a public attachment on a private ticket, which
/// starts its recovery with `Do not push this file`, and each other refusal as it is.
fn attached(message: &str) -> String {
    if message.starts_with("the public attachment ")
        && message.contains("names the ticket")
        && message.contains("Do not push this file")
    {
        ATTACHED.to_owned()
    } else {
        message.to_owned()
    }
}

/// The refusal of a receive record of Gossil that `g_receive` does not match.
const RECEIVE: &str = "the receive records of Gossil in g_receive differ from rcvfrom, which only an edit of the file by hand does; restore a backup with gos v backup --repository REPO --restore BACKUP";

#[tokio::test]
/// The full proof refuses each stored row that is not exactly what replay of the
/// issue artifacts gives, in every admitted table, and changes nothing. The proof of
/// the task or of the project refuses each change to the rows of that issue. The
/// read, the list and a write refuse only a change to a fact that each one reads.
/// A new open admits each change, since none is a fact that open reads.
async fn verify_refuses_each_changed_issue_row() {
    let tag = format!("(SELECT tagid FROM tag WHERE tagname='tkt-{K}')");
    let last = "(SELECT max(rcvid) FROM rcvfrom)";
    const PROJECTION: &str = "recording native projection differs";
    let cases = [
        ("a second artifact", format!("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES({tag},1,1,1,NULL,0,1)"), "names the ticket of the private task or project"),
        ("an attachment", format!("INSERT INTO attachment(attachid,isLatest,mtime,src,target,filename,comment,user) VALUES(1,1,0,NULL,'{K}','f','c','u')"), ATTACHED),
        ("an artifact that is not a ticket", format!("UPDATE tagxref SET rid=1 WHERE tagid={tag}"), "only one complete Gest task or project creation per ticket ID is supported in this build"),
        ("a changed ticket title", "UPDATE ticket SET title='\"other\"' WHERE tkt_uuid IS NOT NULL".to_owned(), DIFFERS),
        ("a changed change row", "UPDATE ticketchng SET tkt_user='other'".to_owned(), DIFFERS),
        ("a changed event comment", "UPDATE event SET comment='other' WHERE type='t'".to_owned(), PROJECTION),
        ("a tag row without a RID", "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(8,2,1,1,'other',0,NULL)".to_owned(), PROJECTION),
        ("a changed tag row", format!("UPDATE tagxref SET tagtype=2 WHERE tagid={tag}"), PROJECTION),
        ("a renamed tag", format!("UPDATE tag SET tagname='tkt-x' WHERE tagid={tag}"), DIFFERS),
        ("an unrelated tag", "INSERT INTO tag(tagname) VALUES('unrelated')".to_owned(), PROJECTION),
        ("a public ticket", format!("DELETE FROM private WHERE rid=(SELECT rid FROM tagxref WHERE tagid={tag})"), "is in the private ledger, as private content that Gossil wrote, and it is no longer in the table private of Fossil, as after a stock fossil publish"),
        ("a changed task row", "UPDATE g_gest_tasks SET title='other'".to_owned(), DIFFERS),
        ("a changed project row", "UPDATE g_gest_projects SET archived_at='2026-11-19T00:00:00Z'".to_owned(), DIFFERS),
        ("a missing project row", "DELETE FROM g_gest_projects".to_owned(), DIFFERS),
        ("an unclustered row", format!("INSERT INTO unclustered(rid) SELECT rid FROM tagxref WHERE tagid={tag}"), PROJECTION),
        ("an unsent row", format!("INSERT INTO unsent(rid) SELECT rid FROM tagxref WHERE tagid={tag}"), "unsupported nonempty table: unsent"),
        ("a leaf row", format!("INSERT INTO leaf(rid) SELECT rid FROM tagxref WHERE tagid={tag}"), PROJECTION),
        ("a blob without a receipt", format!("UPDATE blob SET rcvid=NULL WHERE rid=(SELECT rid FROM tagxref WHERE tagid={tag})"), DIFFERS),
        ("a blob under the root receipt", format!("UPDATE blob SET rcvid=1 WHERE rid=(SELECT rid FROM tagxref WHERE tagid={tag})"), "recording native projection differs"),
        ("a receipt from another user", format!("UPDATE rcvfrom SET uid=1 WHERE rcvid={last}"), RECEIVE),
        ("a receipt with a nonce", format!("UPDATE rcvfrom SET nonce='n' WHERE rcvid={last}"), "recording local receipt policy"),
        ("a receipt from an address", format!("UPDATE rcvfrom SET ipaddr='127.0.0.1' WHERE rcvid={last}"), "recording local receipt policy"),
        ("a receipt that no artifact owns", "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL); INSERT INTO g_receive SELECT rcvid,mtime FROM rcvfrom WHERE rcvid=(SELECT max(rcvid) FROM rcvfrom)".to_owned(), "recording unexplained receipt"),
        ("a backlink from the ticket", format!("INSERT INTO backlink(target,srctype,srcid,mtime) SELECT 'x',1,rid,0 FROM tagxref WHERE tagid={tag}"), "unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes"),
        ("a change row of the artifact under another ticket", format!("INSERT INTO ticketchng(tkt_id,tkt_rid,tkt_mtime,tkt_user) SELECT 999,rid,0,'u' FROM tagxref WHERE tagid={tag}"), DIFFERS),
        ("a second event of the ticket", format!("INSERT INTO event(type,tagid,mtime,objid,user,comment) VALUES('t',{tag},0,999,'u','forged')"), PROJECTION),
        ("a second typed row", "INSERT INTO g_gest_tasks SELECT 'shared',id,project_id,title,priority,status,description,assigned_to,metadata,resolved_at,created_at,updated_at FROM g_gest_tasks".to_owned(), DIFFERS),
        ("a ticket row without an artifact", "INSERT INTO ticket(tkt_uuid) VALUES('x')".to_owned(), DIFFERS),
        ("an artifact whose K is not its tag", format!("UPDATE tag SET tagname='tkt-{OTHER_K}' WHERE tagname='tkt-{K}';UPDATE ticket SET tkt_uuid='{OTHER_K}' WHERE tkt_uuid='{K}'"), DIFFERS),
    ];
    // The exact result of the proof of the task K and of the project PROJECT_K for each
    // case. The proof of one issue reads the rows of that issue by index, and checks that
    // each table that admission keeps empty is empty. A case that both proofs admit adds a
    // row that no index of the issue reaches, or a typed row in another scope, so only
    // the full proof sees it.
    type Proof = Result<(), &'static str>;
    let proofs: [(&str, Proof, Proof); 29] = [
        ("a second artifact", Err(DIFFERS), Ok(())),
        ("an attachment", Err(ATTACHED), Err(ATTACHED)),
        ("an artifact that is not a ticket", Err(DIFFERS), Ok(())),
        ("a changed ticket title", Err(DIFFERS), Err(DIFFERS)),
        ("a changed change row", Err(DIFFERS), Err(DIFFERS)),
        ("a changed event comment", Err(PROJECTION), Err(PROJECTION)),
        ("a tag row without a RID", Ok(()), Ok(())),
        ("a changed tag row", Err(PROJECTION), Ok(())),
        ("a renamed tag", Err("issue ticket not found"), Ok(())),
        ("an unrelated tag", Ok(()), Ok(())),
        ("a public ticket", Err(DIFFERS), Ok(())),
        ("a changed task row", Err(DIFFERS), Ok(())),
        ("a changed project row", Ok(()), Err(DIFFERS)),
        ("a missing project row", Err(NO_PROJECT), Err(DIFFERS)),
        ("an unclustered row", Err(DIFFERS), Ok(())),
        ("an unsent row", Err(DIFFERS), Ok(())),
        ("a leaf row", Err(DIFFERS), Ok(())),
        ("a blob without a receipt", Err(DIFFERS), Ok(())),
        ("a blob under the root receipt", Err(DIFFERS), Ok(())),
        ("a receipt from another user", Err(DIFFERS), Ok(())),
        ("a receipt with a nonce", Err(DIFFERS), Ok(())),
        ("a receipt from an address", Err(DIFFERS), Ok(())),
        ("a receipt that no artifact owns", Ok(()), Ok(())),
        (
            "a backlink from the ticket",
            Err(
                "unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes",
            ),
            Err(
                "unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes",
            ),
        ),
        (
            "a change row of the artifact under another ticket",
            Ok(()),
            Ok(()),
        ),
        ("a second event of the ticket", Ok(()), Ok(())),
        ("a second typed row", Ok(()), Ok(())),
        ("a ticket row without an artifact", Ok(()), Ok(())),
        (
            "an artifact whose K is not its tag",
            Err("issue ticket not found"),
            Ok(()),
        ),
    ];
    for (case, sql, message) in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        let mut owner = repository(&path).await;
        create_both(&mut owner).await;
        prove(&mut owner, K).await.unwrap();
        tamper(&mut owner, &sql).await;
        let before = snapshot(&mut owner).await;
        let (_, task, project) = proofs.iter().find(|row| row.0 == case).expect(case);
        let result = |proof: Result<IssueTicket, StorageError>| {
            proof
                .map(|_| ())
                .map_err(|error| attached(&error.to_string()))
        };
        let task_proof = result(prove(&mut owner, K).await);
        assert_eq!(task_proof, task.map_err(str::to_owned), "{case}: task");
        let project_proof = result(prove(&mut owner, PROJECT_K).await);
        assert_eq!(
            project_proof,
            project.map_err(str::to_owned),
            "{case}: project"
        );
        if case == "an artifact whose K is not its tag" {
            let renamed = result(prove(&mut owner, OTHER_K).await);
            assert_eq!(renamed, Err(DIFFERS.to_owned()), "{case}");
        }
        let verified = owner.verify(limits().admission).await.unwrap_err();
        // A public ticket is private content made public, and a public artifact with the
        // tag of a private ticket would send its ID. Each refusal names the hash.
        if case == "a public ticket" || case == "a second artifact" {
            assert!(verified.to_string().contains(message), "{case}: {verified}");
        } else {
            assert_eq!(attached(&verified.to_string()), message, "{case}");
        }
        assert_eq!(snapshot(&mut owner).await, before, "{case}");
        // The read parses the one artifact that the tag names, and compares no row.
        let read = result(owner.read_private_issue(K, limits()).await);
        let expected = match case {
            "a second artifact" => Err("recording SQL count limit"),
            "an artifact that is not a ticket" => Err(UNSUPPORTED),
            "a renamed tag" | "an artifact whose K is not its tag" => Err("issue ticket not found"),
            "a blob without a receipt" => Err("recording full content unavailable"),
            _ => Ok(()),
        };
        assert_eq!(read, expected.map_err(str::to_owned), "{case}: read");
        // The list prints the typed rows that join a ticket, a tag and a blob.
        let list = owner.list_private_issues(limits()).await.unwrap();
        let expected = match case {
            "a second artifact" => 3,
            "a renamed tag" | "a missing project row" => 1,
            _ => 2,
        };
        assert_eq!(list.len(), expected, "{case}: list");
        // A write refuses only a change to a fact that it reads.
        let write = result(create_with(&mut owner, &artifact_for(OTHER_K, "n"), limits()).await);
        let expected = match case {
            "a changed project row" | "a missing project row" => Err(TASK_PROJECT),
            "an artifact whose K is not its tag" => Err(UNSUPPORTED),
            // Each write command checks the tables that must stay empty.
            "an attachment" | "a backlink from the ticket" => Err(message),
            _ => Ok(()),
        };
        // A write runs the rule of the public artifacts that verify runs.
        if case == "a receipt from another user" {
            assert_eq!(write, Err(RECEIVE.to_owned()), "{case}: write");
        } else if case == "a public ticket" || case == "a second artifact" {
            let refused = write.unwrap_err();
            assert!(refused.contains(message), "{case}: write: {refused}");
        } else {
            assert_eq!(write, expected.map_err(str::to_owned), "{case}: write");
        }
        drop(owner);
        assert!(
            LocalOwnerRepository::open(&path, limits().admission)
                .await
                .is_ok(),
            "{case}"
        );
    }
}

#[tokio::test]
/// The list call reads the typed rows and replays no artifact, so it passes under a
/// parser entry ceiling of one. It returns the tasks and projects in receipt order
/// and changes nothing. No ceiling bounds the count of issues or their total content.
/// The ceiling of one row still binds, and a bad task prefix refuses before any read.
async fn the_list_reads_every_issue_in_receipt_order() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("repo");
    let mut owner = repository(&path).await;
    assert_eq!(owner.list_private_issues(limits()).await.unwrap(), vec![]);
    let mut stored = Vec::new();
    for bytes in [
        project_for(PROJECT_K, "k"),
        artifact_for(OTHER_K, "n"),
        project_for(P_K, "p"),
        artifact_for(K, "m"),
    ] {
        stored.push(create_with(&mut owner, &bytes, limits()).await.unwrap());
    }
    let before = snapshot(&mut owner).await;
    assert_eq!(owner.list_private_issues(limits()).await.unwrap(), stored);
    let mut one = limits();
    one.admission.parser.entries = 1;
    assert_eq!(owner.list_private_issues(one).await.unwrap(), stored);
    // No ceiling bounds the count of typed rows that the list reads.
    let mut few = limits();
    few.sql_rows = 1;
    let listed = owner.list_private_issues(few).await.unwrap();
    assert_eq!(listed, stored);
    // No total content ceiling bounds the list either, as in `verify`.
    let mut totals = limits();
    totals.admission.content.max_total_stored_bytes = 64;
    totals.admission.content.max_total_decoded_bytes = 64;
    assert_eq!(owner.list_private_issues(totals).await.unwrap(), stored);
    // The ceiling of one row still binds.
    let mut row = limits();
    row.admission.parser.input_bytes = 16;
    assert!(owner.list_private_issues(row).await.is_err());
    assert_eq!(snapshot(&mut owner).await, before);
    // A prefix that is empty, too long or not in the k to z alphabet refuses before
    // any read.
    for prefix in ["", "a", "kK", &"k".repeat(33)] {
        assert_eq!(
            owner
                .find_task(prefix, limits().admission)
                .await
                .err()
                .map(|error| error.to_string())
                .as_deref(),
            Some("invalid issue ID prefix"),
            "{prefix}"
        );
    }
    assert_eq!(snapshot(&mut owner).await, before);
    // One more task is listed too, with the same small row ceiling.
    create_with(
        &mut owner,
        &artifact_for("0000000000000000000000000000000000000004", "o"),
        limits(),
    )
    .await
    .unwrap();
    assert_eq!(owner.list_private_issues(few).await.unwrap().len(), 5);
}

#[tokio::test]
/// Task show trusts the type of no typed row. A task ID stored as a blob still
/// matches its prefix, and then the lookup refuses it and changes nothing.
async fn the_lookup_refuses_a_task_id_that_is_not_text() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    create_both(&mut owner).await;
    tamper(
        &mut owner,
        "PRAGMA ignore_check_constraints=ON;UPDATE g_gest_tasks SET id=CAST(id AS BLOB)",
    )
    .await;
    let before = snapshot(&mut owner).await;
    assert_eq!(
        owner
            .find_task("m", limits().admission)
            .await
            .err()
            .map(|error| error.to_string())
            .as_deref(),
        Some("a stored typed row does not hold a valid task or project")
    );
    assert_eq!(snapshot(&mut owner).await, before);
}

#[tokio::test]
/// The writer refuses a project whose Gest ID a task holds, and a task whose Gest ID a
/// project holds, before any effect.
async fn the_writer_refuses_a_gest_id_of_the_other_kind() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    create_both(&mut owner).await;
    create_with(&mut owner, &project_for(P_K, "p"), limits())
        .await
        .unwrap();
    for bytes in [
        project_for("0000000000000000000000000000000000000002", "m"),
        artifact_for(OTHER_K, "p"),
    ] {
        let before = snapshot(&mut owner).await;
        let error = create_with(&mut owner, &bytes, limits()).await.unwrap_err();
        assert_eq!(error.to_string(), UNSUPPORTED);
        assert_eq!(snapshot(&mut owner).await, before);
    }
}

#[tokio::test]
/// The full proof refuses a project whose artifact reuses the Gest ID of a task, though
/// its own rows are exact. Open and the read of the project admit it, since neither
/// compares the rows of other issues. The full proof accepts the same copy with its
/// own Gest ID.
async fn verify_refuses_a_project_that_reuses_a_task_gest_id() {
    for (letter, admitted) in [("m", false), ("p", true)] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        let mut owner = repository(&path).await;
        create_both(&mut owner).await;
        // A second repository holds the project at the RID, receipt, tag and ticket ID
        // that it would take in the first, so its rows can be copied unchanged.
        let mut donor = repository(&temp.path().join("donor")).await;
        create_with(&mut donor, &project_for(PROJECT_K, "k"), limits())
            .await
            .unwrap();
        create_with(&mut donor, &artifact_for(OTHER_K, "z"), limits())
            .await
            .unwrap();
        let project = create_with(&mut donor, &project_for(P_K, letter), limits())
            .await
            .unwrap();
        let tag = format!("tagname='tkt-{P_K}'");
        let typed = format!("id='{}'", letter.repeat(32));
        let compartment = format!("compartment_id='{}'", letter.repeat(32));
        for (table, filter) in [
            ("rcvfrom", "rcvid=4"),
            ("g_receive", "rcvid=4"),
            ("blob", "rid=4"),
            ("private", "rid=4"),
            ("g_private_ledger", "rid=4"),
            ("tag", tag.as_str()),
            ("tagxref", "rid=4"),
            ("ticket", "tkt_id=3"),
            ("ticketchng", "tkt_rid=4"),
            ("event", "objid=4"),
            ("g_gest_projects", typed.as_str()),
            ("g_compartment", compartment.as_str()),
        ] {
            copy_rows(&mut donor, &mut owner, table, filter).await;
        }
        assert_eq!(
            owner.read_private_issue(P_K, limits()).await.unwrap(),
            project
        );
        let verified = owner.verify(limits().admission).await;
        drop(owner);
        assert!(
            LocalOwnerRepository::open(&path, limits().admission)
                .await
                .is_ok()
        );
        if admitted {
            assert_eq!(verified.unwrap().issues, 3);
        } else {
            assert_eq!(verified.unwrap_err().to_string(), DIFFERS);
        }
    }
}

#[tokio::test]
/// A writer that holds the admission of a repository whose marker now names
/// catalog 4 refuses before any effect.
async fn the_writer_refuses_an_older_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    tamper(
        &mut owner,
        "PRAGMA ignore_check_constraints=ON;UPDATE g_storage SET storage_version=4",
    )
    .await;
    let before = snapshot(&mut owner).await;
    let error = create(&mut owner).await.unwrap_err();
    assert!(error.to_string().contains("catalog"), "{error}");
    assert_eq!(snapshot(&mut owner).await, before);
}

/// A TEXT or BLOB value counts its own bytes in a row, and any other value counts 9.
#[test]
fn value_bytes_counts_each_kind_of_value() {
    for (value, bytes) in [
        (Value::Text("abc".into()), 3),
        (Value::Blob(vec![0; 5]), 5),
        (Value::Integer(i64::MAX), 9),
        (Value::Real(2.5), 9),
        (Value::Null, 9),
    ] {
        assert_eq!(value_bytes(&value), bytes, "{value:?}");
    }
}

/// Fossil `htmlize` escapes exactly five characters.
#[test]
fn htmlize_escapes_the_five_fossil_characters() {
    assert_eq!(
        htmlize("<a href='x'>&\"é"),
        "&lt;a href=&#39;x&#39;&gt;&amp;&quot;é"
    );
}

/// The refusal of the binding admission.
const BINDING_STATE: &str = "unsupported project binding state";

/// Create a catalog 9 repository with the checkout `work` registered at `DIR/root`.
/// # Arguments
/// * `dir` - An empty directory, which gets the repository `repo` and the root `root`.
/// # Returns
/// The admitted owner.
async fn registered(dir: &std::path::Path) -> LocalOwnerRepository {
    let root = dir.join("root");
    std::fs::create_dir(&root).unwrap();
    let mut owner = repository(&dir.join("repo")).await;
    owner
        .register_checkout("work", &root.canonicalize().unwrap(), limits().admission)
        .await
        .unwrap();
    owner
}

/// Write one artifact through the `issue init` writer for a checkout.
/// # Arguments
/// * `owner` - The admitted owner.
/// * `bytes` - The creation artifact.
/// * `checkout` - The checkout ID.
/// # Returns
/// The writer's result.
async fn init_with(
    owner: &mut LocalOwnerRepository,
    bytes: &[u8],
    checkout: &str,
) -> Result<IssueTicket, StorageError> {
    owner
        .init_private_project(
            ProjectInitRequest {
                artifact: bytes,
                checkout_id: checkout,
            },
            limits(),
        )
        .await
}

/// Emit the creation artifact of a fixture project that is archived.
/// # Arguments
/// * `k` - The K card.
/// * `letter` - The letter that the 32 letters of the Gest ID repeat.
/// # Returns
/// The artifact bytes.
fn archived_project(k: &str, letter: &str) -> Vec<u8> {
    use serde_json::json;
    let project = crate::gest_project_values::project_from_values(
        crate::gest_project_values::ProjectValueInputs {
            gest_id: json!(letter.repeat(32)),
            archived_at: json!("2026-11-19T00:00:00Z"),
            created_at: json!("2026-11-18T12:00:00Z"),
            updated_at: json!("2026-11-18T12:00:00Z"),
        },
    )
    .unwrap();
    let date = NativeDate::parse(b"2026-11-18T12:00:00Z").unwrap();
    crate::gest_ticket::project_creation_bytes(&project, k.as_bytes(), b"agent", date, 65_536)
        .unwrap()
}

#[tokio::test]
/// CAT-T01 and GEST-T08 for `issue init`: a failure injected after each write step,
/// the binding step included, leaves every table and every byte unchanged and the
/// checkout unbound. The same owner then binds the project, and a new open admits it.
async fn an_init_failure_before_commit_leaves_every_byte_unchanged() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("repo");
    let mut owner = registered(temp.path()).await;
    let project = project_for(PROJECT_K, "p");
    for phase in [
        IssuePhase::Receipt,
        IssuePhase::Content,
        IssuePhase::Tag,
        IssuePhase::Ticket,
        IssuePhase::Event,
        IssuePhase::Typed,
        IssuePhase::Binding,
        IssuePhase::Admission,
    ] {
        let tables = snapshot(&mut owner).await;
        let files = file_bytes(&path);
        ISSUE_FAILURE.with(|selected| selected.set(Some(phase)));
        let error = init_with(&mut owner, &project, "work").await.unwrap_err();
        ISSUE_FAILURE.with(|selected| selected.set(None));
        assert_eq!(
            error.to_string(),
            "injected issue ticket failure",
            "{phase:?}"
        );
        assert_eq!(file_bytes(&path), files, "{phase:?}");
        assert_eq!(snapshot(&mut owner).await, tables, "{phase:?}");
        assert_eq!(owner.bound_project("work", limits()).await.unwrap(), None);
    }
    let stored = init_with(&mut owner, &project, "work").await.unwrap();
    assert_eq!(stored.ticket_id, PROJECT_K);
    let bound = Some("p".repeat(32));
    assert_eq!(owner.bound_project("work", limits()).await.unwrap(), bound);
    assert_eq!(owner.bound_project("other", limits()).await.unwrap(), None);
    drop(owner);
    let mut reopened = LocalOwnerRepository::open(&path, limits().admission)
        .await
        .unwrap();
    assert_eq!(
        reopened.bound_project("work", limits()).await.unwrap(),
        bound
    );
    assert_eq!(
        reopened
            .read_private_issue(PROJECT_K, limits())
            .await
            .unwrap(),
        stored
    );
}

#[tokio::test]
/// The `issue init` writer refuses a task creation, an unknown checkout, a checkout
/// that already has a project, a repository that holds an unbound project, and a
/// repository without a registration, before any effect.
async fn init_refuses_a_task_an_unknown_checkout_and_a_bound_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = registered(temp.path()).await;
    for (bytes, checkout) in [(artifact(), "work"), (project_for(PROJECT_K, "p"), "other")] {
        let before = snapshot(&mut owner).await;
        let error = init_with(&mut owner, &bytes, checkout).await.unwrap_err();
        assert_eq!(error.to_string(), INIT_REFUSED);
        assert_eq!(snapshot(&mut owner).await, before);
    }
    init_with(&mut owner, &project_for(PROJECT_K, "p"), "work")
        .await
        .unwrap();
    let before = snapshot(&mut owner).await;
    let error = init_with(&mut owner, &project_for(OTHER_K, "q"), "work")
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), INIT_REFUSED);
    assert_eq!(snapshot(&mut owner).await, before);
    let unbound = tempfile::tempdir().unwrap();
    let mut owner = registered(unbound.path()).await;
    create_with(&mut owner, &project_for(OTHER_K, "q"), limits())
        .await
        .unwrap();
    let before = snapshot(&mut owner).await;
    let error = init_with(&mut owner, &project_for(PROJECT_K, "p"), "work")
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), INIT_REFUSED);
    assert_eq!(snapshot(&mut owner).await, before);
    let unregistered = tempfile::tempdir().unwrap();
    let mut owner = repository(&unregistered.path().join("repo")).await;
    let error = init_with(&mut owner, &project_for(PROJECT_K, "p"), "work")
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), INIT_REFUSED);
}

#[tokio::test]
/// Admission accepts only the two binding rows that `issue init` writes. It refuses
/// each changed, missing or extra row, a project that no admitted project ticket
/// holds, a task, an archived project, and values that are not text. Before each
/// change, the list call returns every issue of the bound repository. After the
/// change, the reader of the binding, the list call and a new open all refuse, and
/// nothing changes.
async fn admission_refuses_each_changed_binding_row() {
    let (task, archived, unknown) = ("m".repeat(32), "r".repeat(32), "q".repeat(32));
    let both = |id: &str| {
        format!(
            "UPDATE g_project_binding SET project_id='{id}';UPDATE g_checkout_project SET project_id='{id}'"
        )
    };
    let cases = [
        (
            "a binding without its checkout project",
            "DELETE FROM g_checkout_project".to_owned(),
        ),
        (
            "a checkout project without its binding",
            "DELETE FROM g_project_binding".to_owned(),
        ),
        (
            "another root",
            "UPDATE g_project_binding SET root=root||'/x'".to_owned(),
        ),
        ("a project that no ticket holds", both(&unknown)),
        ("a task as the project", both(&task)),
        ("an archived project", both(&archived)),
        (
            "a checkout project of another project",
            format!("UPDATE g_checkout_project SET project_id='{archived}'"),
        ),
        (
            "a second binding",
            format!(
                "INSERT INTO g_project_binding SELECT checkout_id,'{archived}',root||'/x' FROM g_project_binding"
            ),
        ),
        (
            "a binding project ID as a blob",
            "UPDATE g_project_binding SET project_id=CAST(project_id AS BLOB)".to_owned(),
        ),
        (
            "a checkout project ID as a blob",
            "UPDATE g_checkout_project SET project_id=CAST(project_id AS BLOB)".to_owned(),
        ),
        (
            "a root as a blob",
            "UPDATE g_project_binding SET root=CAST(root AS BLOB)".to_owned(),
        ),
    ];
    for (case, sql) in cases {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        let mut owner = registered(temp.path()).await;
        init_with(&mut owner, &project_for(PROJECT_K, "k"), "work")
            .await
            .unwrap();
        create(&mut owner).await.unwrap();
        create_with(&mut owner, &archived_project(OTHER_K, "r"), limits())
            .await
            .unwrap();
        let listed = owner.list_private_issues(limits()).await.unwrap();
        assert_eq!(listed.len(), 3, "{case}");
        assert!(
            matches!(listed[0].record, IssueRecord::Project(_)),
            "{case}"
        );
        tamper(&mut owner, &sql).await;
        let before = snapshot(&mut owner).await;
        let error = owner.bound_project("work", limits()).await.unwrap_err();
        assert_eq!(error.to_string(), BINDING_STATE, "{case}");
        let error = owner.list_private_issues(limits()).await.unwrap_err();
        assert_eq!(error.to_string(), BINDING_STATE, "{case}");
        assert_eq!(snapshot(&mut owner).await, before, "{case}");
        drop(owner);
        let refused = LocalOwnerRepository::open(&path, limits().admission)
            .await
            .err()
            .unwrap();
        assert_eq!(refused.to_string(), BINDING_STATE, "{case}");
    }
}

#[tokio::test]
/// A checkout ID in a binding table that is not the text ID of the registered
/// checkout breaks a foreign key. The writer cannot store it. When a write with the
/// foreign keys off stores it, the check of the binding at open refuses it, without
/// the foreign key check, and changes no byte.
async fn admission_refuses_a_binding_of_another_checkout() {
    for sql in [
        "UPDATE g_project_binding SET checkout_id=CAST(checkout_id AS BLOB)",
        "UPDATE g_checkout_project SET checkout_id=CAST(checkout_id AS BLOB)",
        "UPDATE g_checkout_project SET checkout_id='other'",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("repo");
        let mut owner = registered(temp.path()).await;
        init_with(&mut owner, &project_for(PROJECT_K, "p"), "work")
            .await
            .unwrap();
        let mut tx = owner.store.begin_write().await.unwrap();
        assert!(tx.execute(sql).await.is_err(), "{sql}");
        // The failed statement latches its error, so the rollback reports it again.
        assert!(tx.rollback().await.is_err(), "{sql}");
        drop(owner);
        let database = libsql::Builder::new_local(&path).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection
            .execute_batch(&format!("PRAGMA foreign_keys=OFF;{sql}"))
            .await
            .unwrap();
        drop(connection);
        // Open does not run the foreign key check, whose cost grows with the history,
        // but its check of the rows of each checkout refuses a checkout ID that is not
        // the text ID of a registered checkout.
        let files = file_bytes(&path);
        let refused = LocalOwnerRepository::open(&path, limits().admission)
            .await
            .err()
            .unwrap();
        assert_eq!(
            refused.to_string(),
            "checkout rows name no registered checkout",
            "{sql}"
        );
        assert_eq!(file_bytes(&path), files, "{sql}");
    }
}

#[tokio::test]
/// The full proof bounds each artifact and each row, and no total: it passes under
/// total content ceilings and a parser entry ceiling far below what the whole
/// repository needs, and still refuses one artifact over its own ceiling. The prefix
/// lookup refuses an invalid prefix and finds a task or a project.
async fn the_proof_has_no_total_ceiling() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("repo");
    let mut owner = repository(&path).await;
    create_with(&mut owner, &project_for(PROJECT_K, "k"), limits())
        .await
        .unwrap();
    for (k, letter) in [(K, "m"), (OTHER_K, "n")] {
        create_with(&mut owner, &artifact_for(k, letter), limits())
            .await
            .unwrap();
    }
    let mut small = limits().admission;
    small.content.max_total_stored_bytes = 64;
    small.content.max_total_decoded_bytes = 64;
    small.parser.entries = 20;
    let before = snapshot(&mut owner).await;
    let summary = owner.verify(small).await.unwrap();
    assert_eq!((summary.checkins, summary.issues), (0, 3));
    assert!(summary.tables > 0);
    let mut narrow = small;
    narrow.parser.input_bytes = 64;
    let refused = owner.verify(narrow).await.unwrap_err();
    assert_eq!(refused.to_string(), "recording native artifact validation");
    for id in ["m".repeat(32), "k".repeat(32)] {
        let ticket = owner.verify_issue(&id, small).await.unwrap();
        let expected = if id.starts_with('m') { K } else { PROJECT_K };
        assert_eq!(ticket.ticket_id, expected);
    }
    for (prefix, found) in [
        ("m", IssueMatch::One("m".repeat(32))),
        ("kk", IssueMatch::One("k".repeat(32))),
        ("o", IssueMatch::None),
    ] {
        assert_eq!(
            owner.find_issue(prefix, small).await.unwrap(),
            found,
            "{prefix}"
        );
    }
    for invalid in ["", "a", &"k".repeat(33)] {
        let refused = owner.find_issue(invalid, small).await.unwrap_err();
        assert_eq!(refused.to_string(), "invalid issue ID prefix", "{invalid}");
    }
    assert_eq!(snapshot(&mut owner).await, before);
}

#[tokio::test]
/// The proof of one issue refuses each row that names its artifact or its Gest ID. A
/// row in a table that admission keeps empty gets the refusal of that table. A row of
/// the `mlink` or `plink` table, or a `combined` project row with the Gest ID of the
/// task, gets the fixed refusal. The full proof refuses each.
async fn the_issue_proof_refuses_each_row_that_names_its_artifact() {
    let rid = format!(
        "(SELECT rid FROM tagxref WHERE tagid=(SELECT tagid FROM tag WHERE tagname='tkt-{K}'))"
    );
    let empty = |table: &str| format!("unsupported nonempty table: {table}");
    let task = "m".repeat(32);
    let other = "n".repeat(32);
    for (sql, expected, full_expected) in [
        (
            format!("INSERT INTO phantom(rid) SELECT {rid}"),
            empty("phantom"),
            empty("phantom"),
        ),
        (
            format!("INSERT INTO orphan(rid,baseline) SELECT {rid},1"),
            empty("orphan"),
            empty("orphan"),
        ),
        (
            format!("INSERT INTO cherrypick(parentid,childid,isExclude) SELECT {rid},1,0"),
            DIFFERS.to_owned(),
            // The public root names the private ticket, which the rule of the public
            // artifacts refuses before the proof counts the rows of the Q cards.
            // The test compares the words of this refusal, which name both hashes.
            "names the private artifact".to_owned(),
        ),
        (
            format!("INSERT INTO cherrypick(parentid,childid,isExclude) SELECT 1,{rid},0"),
            DIFFERS.to_owned(),
            // A Q card of stock Fossil gives a row, so the proof counts the rows of
            // the Q cards that it replays.
            "recording native projection differs".to_owned(),
        ),
        (
            format!(
                "INSERT INTO g_gest_notes(scope_key,id,entity_id,entity_type,body,created_at,updated_at) VALUES('combined','{other}','{task}','task','b','x','x')"
            ),
            empty("g_gest_notes"),
            empty("g_gest_notes"),
        ),
        (
            format!(
                "INSERT INTO g_gest_relationships(scope_key,id,rel_type,source_id,source_type,target_id,target_type,created_at,updated_at) VALUES('combined','{other}','blocks','{task}','task','{other}','task','x','x')"
            ),
            empty("g_gest_relationships"),
            empty("g_gest_relationships"),
        ),
        (
            format!("DELETE FROM ticket WHERE tkt_uuid='{K}'"),
            DIFFERS.to_owned(),
            DIFFERS.to_owned(),
        ),
        (
            format!("INSERT INTO g_gest_projects VALUES('combined','{task}','x','x',NULL)"),
            DIFFERS.to_owned(),
            DIFFERS.to_owned(),
        ),
        (
            format!("INSERT INTO mlink(mid,fid,fnid) SELECT {rid},0,1"),
            DIFFERS.to_owned(),
            empty("mlink"),
        ),
        (
            format!("INSERT INTO mlink(mid,fid,fnid) SELECT 1,{rid},1"),
            DIFFERS.to_owned(),
            empty("mlink"),
        ),
        (
            format!("INSERT INTO mlink(mid,fid,fnid,pid) SELECT 1,0,1,{rid}"),
            DIFFERS.to_owned(),
            empty("mlink"),
        ),
        (
            format!("INSERT INTO plink(pid,cid,isprim,mtime) SELECT {rid},1,1,0"),
            DIFFERS.to_owned(),
            // A root with a parent is no root.
            "unsupported required public graph closure".to_owned(),
        ),
        (
            format!("INSERT INTO plink(pid,cid,isprim,mtime) SELECT 1,{rid},1,0"),
            DIFFERS.to_owned(),
            empty("plink"),
        ),
        (
            format!("DELETE FROM g_private_ledger WHERE rid={rid}"),
            DIFFERS.to_owned(),
            // Gossil wrote the private issue, so the proof refuses it with no row of the
            // private ledger.
            "recording native projection differs".to_owned(),
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        create_with(&mut owner, &project_for(PROJECT_K, "k"), limits())
            .await
            .unwrap();
        create(&mut owner).await.unwrap();
        prove(&mut owner, K).await.unwrap();
        tamper(&mut owner, &sql).await;
        let before = snapshot(&mut owner).await;
        let refused = prove(&mut owner, K).await.unwrap_err();
        assert_eq!(refused.to_string(), expected, "{sql}");
        let full = owner.verify(limits().admission).await.unwrap_err();
        if full_expected.starts_with("names ") {
            assert!(full.to_string().contains(&full_expected), "{sql}: {full}");
            assert!(
                full.to_string().contains("in a cherry-pick Q card"),
                "{sql}: {full}"
            );
        } else {
            assert_eq!(full.to_string(), full_expected, "{sql}");
        }
        assert_eq!(snapshot(&mut owner).await, before, "{sql}");
    }
}

#[tokio::test]
/// A second blob under the receipt of the issue artifact, an `mlink` row whose `pmid`
/// is the artifact and a `plink` row whose `baseid` is the artifact are rows that no
/// index of the issue reaches. The proof of the issue admits each, and the full proof
/// refuses each.
async fn only_the_full_proof_refuses_rows_that_no_index_reaches() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    create_with(&mut owner, &project_for(PROJECT_K, "k"), limits())
        .await
        .unwrap();
    create(&mut owner).await.unwrap();
    let blob = format!(
        "(SELECT rid FROM tagxref WHERE tagid=(SELECT tagid FROM tag WHERE tagname='tkt-{K}'))"
    );
    let sql = format!(
        "INSERT INTO blob(rcvid,size,uuid,content) SELECT rcvid,0,'{}',x'' FROM blob WHERE rid={blob}",
        "f".repeat(64)
    );
    tamper(&mut owner, &sql).await;
    assert_eq!(prove(&mut owner, K).await.unwrap().ticket_id, K);
    // The proof of every stored artifact meets the empty envelope of the blob first.
    let refused = owner.verify(limits().admission).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "native content envelope has no payload"
    );
    for (sql, table) in [
        (
            format!("INSERT INTO mlink(mid,fid,fnid,pmid) SELECT 1,0,1,{blob}"),
            "mlink",
        ),
        (
            format!("INSERT INTO plink(pid,cid,isprim,mtime,baseid) SELECT 1,2,1,0,{blob}"),
            "plink",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut owner = repository(&temp.path().join("repo")).await;
        create_with(&mut owner, &project_for(PROJECT_K, "k"), limits())
            .await
            .unwrap();
        create(&mut owner).await.unwrap();
        tamper(&mut owner, &sql).await;
        assert_eq!(prove(&mut owner, K).await.unwrap().ticket_id, K, "{sql}");
        let refused = owner.verify(limits().admission).await.unwrap_err();
        let expected = format!("unsupported nonempty table: {table}");
        assert_eq!(refused.to_string(), expected, "{sql}");
    }
}

#[tokio::test]
/// The writer refuses a task whose project the repository does not hold, or whose
/// project is archived, and changes no byte. When the typed row of the project goes,
/// the proof of the task refuses it with its own message. The proof of an ID that no
/// task holds refuses too.
async fn a_task_needs_its_project() {
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    let before = snapshot(&mut owner).await;
    let refused = create(&mut owner).await.unwrap_err();
    assert_eq!(refused.to_string(), TASK_PROJECT);
    assert_eq!(snapshot(&mut owner).await, before);
    create_with(&mut owner, &archived_project(PROJECT_K, "k"), limits())
        .await
        .unwrap();
    let before = snapshot(&mut owner).await;
    let refused = create(&mut owner).await.unwrap_err();
    assert_eq!(refused.to_string(), TASK_PROJECT);
    assert_eq!(snapshot(&mut owner).await, before);
    let temp = tempfile::tempdir().unwrap();
    let mut owner = repository(&temp.path().join("repo")).await;
    create_both(&mut owner).await;
    tamper(&mut owner, "DELETE FROM g_gest_projects").await;
    let before = snapshot(&mut owner).await;
    let limits = limits().admission;
    assert_eq!(
        prove(&mut owner, K).await.unwrap_err().to_string(),
        NO_PROJECT
    );
    let refused = owner
        .verify_issue(&"m".repeat(32), limits)
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), NO_PROJECT);
    let refused = owner
        .verify_issue(&"o".repeat(32), limits)
        .await
        .unwrap_err();
    assert_eq!(refused.to_string(), DIFFERS);
    assert_eq!(snapshot(&mut owner).await, before);
}

/// A row counts the bytes of each TEXT and BLOB value, and 9 bytes for each other value.
#[test]
fn a_row_counts_text_and_blob_bytes_and_9_for_a_number() {
    assert_eq!(value_bytes(&Value::Text("abc".into())), 3);
    assert_eq!(value_bytes(&Value::Blob(vec![0; 5])), 5);
    assert_eq!(value_bytes(&Value::Integer(i64::MAX)), 9);
    assert_eq!(value_bytes(&Value::Real(1.5)), 9);
    assert_eq!(value_bytes(&Value::Null), 9);
}

/// A Julian day reads from a real or an integer, and the order of a change row from its
/// RID, with 0 for a row that holds none.
#[test]
fn a_julian_day_and_a_rid_read_from_their_values() {
    assert_eq!(julian_day(&Value::Real(2.5)), Some(2.5));
    assert_eq!(julian_day(&Value::Integer(2)), Some(2.0));
    assert_eq!(julian_day(&Value::Null), None);
    assert_eq!(rid_key(&[Value::Integer(7)], Some(0)), 7);
    assert_eq!(rid_key(&[Value::Null], Some(0)), 0);
    assert_eq!(rid_key(&[], None), 0);
}
