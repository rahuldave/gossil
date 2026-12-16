//! Store and admit the private records of planned changes and of the source registry.
//!
//! A record is two private artifacts. They are its payload, the canonical JSON of
//! [`crate::change_record`], and its carrier, an attachment whose A card targets the K
//! of the artifact entity that the record belongs to (ENC-07). A write of
//! [`LocalOwnerRepository::write_private_records`] stores, in one transaction and under
//! one receive record, a list of new artifact entities, the payload and the carrier of
//! each new record, and the local rows of the source registry that the caller gives.
//!
//! The native rows of a carrier are the rows that stock Fossil 2.29 writes when it
//! receives the carrier as a private artifact. `manifest_crosslink` of `manifest.c`,
//! lines 2633 to 2732, writes them. They are the `attachment` row, with `isLatest` set as Fossil sets it, and
//! the `event` row of type `t` with the comment of an attachment on a ticket. The payload
//! has the `blob` and `private` rows only. Each carrier also has one derived row of
//! `g_change_record`, and a `compartment` declaration one row of `g_compartment`.
//!
//! The full proof replays every carrier and payload in
//! `WriteTransaction::admit_records`, which `admit_issues` calls, and compares every
//! native and derived row. `WriteTransaction::admit_locations` checks the local rows
//! `g_source_location` and `g_git_checkout` against the declared entries.
//!
//! This build writes and admits six record kinds. A `compartment` declaration gives a
//! row of `g_compartment`. A `logical_change` declaration gives a row of `g_change`, and an
//! `issue_change_link` of the role `planned_for` or `implements` a row of `g_change_issue`.
//! `gos v change start` writes the declaration and the `planned_for` link, through
//! `src/storage/change_start.rs`. A `change_version` gives a row of `g_change_commit`, and a
//! `change_point` one row of `g_change_point` for each member, which `gos v change bind`
//! writes. A `change_done` gives a row of `g_change_done`, and `gos v change done` writes it
//! with an `implements` link to each task of the change.
//!
//! Each later kind adds its arm to `derived_rows`, to the plan of the writer and to the check of
//! `WriteTransaction::admit_records`, and takes its table out of the guards of the tables
//! that stay empty.
//!
//! A change of this build has one declaration, with a source and no planned base, and each
//! link is active and replaces nothing. The writer and the proof hold these rules in
//! `check_change` and `check_link`, so the two cannot drift apart.
//!
//! ## Recommendations
//! Keep the rows that the writer stores and the rows that admission expects in this one
//! module, so the two cannot drift apart.
use super::issue_ticket::{
    ArtifactEntity, Creation, IssueLimits, IssueRecord, derive_creation, proof_row_bytes,
};
use super::recorded_history::{
    bounded_rows, bounded_scalar, charge_retained_text, native_name, near_date,
    parse_recording_budgeted, validate_retained_rows,
};
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, Principal, StorageError};
use crate::artifact::ArtifactType;
use crate::change_record::{
    Allowance, Backend, ChangeDone, ChangePoint, ChangeVersion, CommitAlgorithm, CommitRef,
    CompartmentDeclaration, EntityState, ImplementsLink, LogicalChange, Member, ObjectFormat,
    PlannedForLink, ReadOutcome, Record, RecordKind, RecordRef, Role, Scope, Source, carrier_bytes,
    carrier_hash, check_carrier_for, encode_checked, parse_carrier, payload_hash, read_with,
};
use crate::native_date::NativeDate;
use crate::storage::{WriteTransaction, content::Budget, metered_query::SqlWork};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The refusal of a stored record row that differs from the replay of its carrier.
const DIFFERS: &str = "stored record rows differ from the record carriers";

/// Read the RID, receipt and private flag of the blob of one native name.
const BLOB_ROW: &str =
    "SELECT rid,rcvid,EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM blob b WHERE uuid=?1";

/// Read the `g_change_record` row of one carrier by its primary key.
const RECORD_ROW: &str = "SELECT scope_key,payload_hash,record_kind,target_k,carrier_hash,change_key,status,diagnostic FROM g_change_record WHERE scope_key='combined' AND payload_hash=?1 AND record_kind=?2 AND target_k=?3 AND carrier_hash=?4";

/// Read the carrier of a valid record of one payload, kind and K, by a prefix of the
/// primary key.
const VALID_RECORD: &str = "SELECT carrier_hash FROM g_change_record WHERE scope_key='combined' AND payload_hash=?1 AND record_kind=?2 AND target_k=?3 AND status='valid' ORDER BY carrier_hash LIMIT 1";

/// Insert the attachment row of a carrier, as `manifest_crosslink` of Fossil 2.29 does.
const ATTACHMENT: &str = "INSERT INTO attachment(attachid,mtime,src,target,filename,comment,user) VALUES(?1,?2,?3,?4,?5,'',?6)";

/// Set `isLatest` of every attachment of one target and filename, as Fossil does after
/// each insert.
const LATEST: &str = "UPDATE attachment SET isLatest=(mtime==(SELECT max(mtime) FROM attachment WHERE target=?1 AND filename=?2)) WHERE target=?1 AND filename=?2";

/// Insert the `event` row of a carrier on a ticket.
const EVENT: &str = "REPLACE INTO event(type,mtime,objid,user,comment) VALUES('t',?1,?2,?3,?4)";

/// Insert the `g_change_record` row of a valid carrier of this build.
const CHANGE_RECORD: &str = "INSERT INTO g_change_record(scope_key,payload_hash,record_kind,target_k,carrier_hash,change_key,status,diagnostic) VALUES('combined',?1,?2,?3,?4,?5,'valid',NULL)";

/// Insert the `g_compartment` row of a declared registry entry.
const COMPARTMENT: &str = "INSERT INTO g_compartment(scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload) VALUES('combined',?1,?2,?3,?4,?5,?6,?7,?8)";

/// Read the `g_compartment` row of one registry entry, in column order.
const COMPARTMENT_ROW: &str = "SELECT scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload FROM g_compartment WHERE compartment_id=?1 ORDER BY scope_key";

/// The refusal of a `g_compartment` row that differs from the declaration and the ticket
/// of its entry, which the full proof also gives.
const COMPARTMENT_DIFFERS: &str = "stored compartment rows differ from the repository";

/// Read every row of `g_compartment`, in column order and key order.
pub(super) const ALL_COMPARTMENTS: &str = "SELECT scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload FROM g_compartment ORDER BY scope_key,compartment_id";

/// Read the name and the column `gossil_paths` of the ticket of each native compartment.
const NATIVE_PATTERNS: &str = "SELECT c.name,k.gossil_paths,c.compartment_id FROM g_compartment c LEFT JOIN ticket k ON k.tkt_uuid=c.registry_ticket WHERE c.backend='native' AND c.declaration_payload IS NOT NULL ORDER BY c.compartment_id";

/// Read the label of each registry entry.
const LABELS: &str = "SELECT name FROM g_compartment WHERE declaration_payload IS NOT NULL ORDER BY scope_key,compartment_id";

/// The fixed names of the compartments that have no registry entry, which are those of
/// the repository and of the tasks of its project. No label takes one.
pub(crate) const FIXED_COMPARTMENT_NAMES: [&str; 2] = ["main", "issues"];

/// The start of the key of the config row of each compartment, `gossil-compartment:NAME`
/// (D3 of the compartment addressing amendment).
pub(crate) const COMPARTMENT_KEY: &str = "gossil-compartment:";

/// Read the config rows of the compartments, with the type of each value, in key order.
const COMPARTMENT_CONFIG: &str = "SELECT CAST(name AS BLOB),typeof(value),CAST(value AS BLOB) FROM config WHERE name GLOB 'gossil-compartment:*' ORDER BY name";

/// The recovery of a config row of a compartment that differs from the registry.
const CONFIG_RECOVERY: &str = "No gos command writes such a row. Restore the backup that you made before with gos v backup --repository REPO --restore BACKUP";

/// Give the text of a column that a query cast to a blob.
/// # Arguments
/// * `value` - The column, or `None`.
/// # Returns
/// The bytes as text, with each invalid sequence replaced, or `None` for a column that
/// is not a blob, such as `NULL`.
fn blob_text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Blob(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

/// Give the canonical JSON of a string, as the value of a config row holds it.
/// # Arguments
/// * `text` - The string.
/// # Returns
/// The JSON string, with only the escapes that JSON requires.
fn json_string(text: &str) -> String {
    serde_json::Value::String(text.to_owned()).to_string()
}

/// Give the privacy of one `g_compartment` row (D2).
///
/// `main` is shared, and so is each Git entry that `gos v source publish` published. `issues`,
/// each native compartment and each other Git entry are private.
/// # Arguments
/// * `row` - A row of `g_compartment`, in column order.
/// * `published` - The registry ID of each published Git entry.
/// # Returns
/// `shared` or `private`.
fn privacy_of(row: &[Value], published: &BTreeSet<String>) -> &'static str {
    let text = |at: usize| row.get(at).and_then(Value::as_text).map(String::as_str);
    let main = text(2) == Some("main")
        && row.get(3) == Some(&Value::Text("code".into()))
        && row.get(8) == Some(&Value::Null);
    let git = text(5) == Some("git") && text(1).is_some_and(|id| published.contains(id));
    if main || git { "shared" } else { "private" }
}

/// Give the expected config row of one `g_compartment` row (D3, as changed on 2026-12-09).
///
/// Only a shared compartment has a row. A stock clone of the SQLite file keeps every
/// config row, so a row of a private compartment would put its name and ID into the
/// clone. The value is the canonical JSON object of the ID, the privacy, the role and
/// the store of the compartment, with its keys in byte order and no space.
/// # Arguments
/// * `row` - A row of `g_compartment`, in column order.
/// * `published` - The registry ID of each published Git entry.
/// # Returns
/// The key and the value, or `None` for a private compartment.
fn config_row(row: &[Value], published: &BTreeSet<String>) -> Option<(String, String)> {
    let field = |at: usize| row.get(at).and_then(Value::as_text);
    let (id, name, role, store) = (field(1)?, field(2)?, field(3)?, field(4)?);
    let privacy = privacy_of(row, published);
    if privacy != "shared" {
        return None;
    }
    Some((
        format!("{COMPARTMENT_KEY}{name}"),
        format!(
            "{{\"id\":{},\"privacy\":{},\"role\":{},\"store\":{}}}",
            json_string(id),
            json_string(privacy),
            json_string(role),
            json_string(store)
        ),
    ))
}

/// Give the config row of the implicit compartment `main`, which `gos v init` writes.
/// # Arguments
/// * `id` - The project code of the host.
/// # Returns
/// The key and the value.
pub(super) fn main_config(id: &str) -> (String, String) {
    let row = [
        Value::Text("combined".into()),
        Value::Text(id.into()),
        Value::Text("main".into()),
        Value::Text("code".into()),
        Value::Text("native".into()),
        Value::Text("native".into()),
        Value::Null,
        Value::Null,
        Value::Null,
    ];
    // The row has every column of `g_compartment`, so `config_row` gives a value.
    config_row(&row, &BTreeSet::new()).unwrap_or_default()
}

/// Refuse a registry entry whose ticket does not follow the rule of its backend for the
/// path patterns. A native compartment holds the field `gossil_paths`, and a Git entry
/// holds none.
/// # Arguments
/// * `declaration` - The declaration of the entry.
/// * `paths` - The patterns of its ticket, or `None`.
/// * `key` - The registry ID, for the refusal.
/// # Returns
/// Success when the field fits the backend.
/// # Errors
/// Refuses the other two cases by the registry ID.
fn check_paths_for(
    declaration: &CompartmentDeclaration,
    paths: Option<&[String]>,
    key: &str,
) -> Result<(), StorageError> {
    match (declaration.backend, paths) {
        (Backend::Native, Some(_)) | (Backend::Git, None) => Ok(()),
        (Backend::Native, None) => Err(StorageError::state(format!(
            "the native compartment {key} has no field gossil_paths on its ticket"
        ))),
        (Backend::Git, Some(_)) => Err(StorageError::state(format!(
            "the Git registry entry {key} holds the field gossil_paths, which only a native compartment has"
        ))),
    }
}

/// Refuse labels of registry entries that do not each name one compartment.
///
/// The write and the full proof both call it, so they hold one rule.
/// # Arguments
/// * `labels` - The label of each registry entry.
/// # Returns
/// Success when no label is a fixed name and no two labels are equal.
/// # Errors
/// Refuses the first fixed name or repeated label.
pub(super) fn check_labels<'a>(
    labels: impl IntoIterator<Item = &'a str>,
) -> Result<(), StorageError> {
    let mut seen = BTreeSet::new();
    for label in labels {
        if FIXED_COMPARTMENT_NAMES.contains(&label) {
            return Err(StorageError::state(format!(
                "the label {label} is the fixed name of a compartment"
            )));
        }
        if !seen.insert(label) {
            return Err(StorageError::state(format!(
                "two registry entries have the label {label}"
            )));
        }
    }
    Ok(())
}

/// Insert the `g_change` row of a `logical_change` declaration.
const CHANGE: &str = "INSERT INTO g_change(scope_key,change_key,ticket_uuid,declaration_heads) VALUES('combined',?1,?2,?3)";

/// Insert the `g_change_issue` row of a `planned_for` link.
const CHANGE_ISSUE: &str = "INSERT INTO g_change_issue(scope_key,payload_hash,change_key,relation_id,role,issue_key,issue_ticket,active) VALUES('combined',?1,?2,?3,'planned_for',?4,?5,1)";

/// Store the derived row of an `implements` link.
const CHANGE_IMPLEMENTS: &str = "INSERT INTO g_change_issue(scope_key,payload_hash,change_key,relation_id,role,issue_key,issue_ticket,active) VALUES('combined',?1,?2,?3,'implements',?4,?5,1)";

/// Store the derived row of a done mark.
const CHANGE_DONE: &str = "INSERT INTO g_change_done(scope_key,payload_hash,change_key,versions) VALUES('combined',?1,?2,?3)";

/// Read every derived row of a done mark, in key order.
const ALL_CHANGE_DONES: &str = "SELECT scope_key,payload_hash,change_key,versions FROM g_change_done ORDER BY scope_key,payload_hash";

/// Read the payload of the stored done mark of a change, the first by carrier.
const STORED_DONE: &str = "SELECT payload_hash FROM g_change_record WHERE scope_key='combined' AND record_kind='change_done' AND target_k=?1 AND status='valid' ORDER BY carrier_hash LIMIT 1";

/// Read the task of each `implements` link of one change.
const IMPLEMENTED: &str = "SELECT issue_key FROM g_change_issue WHERE scope_key='combined' AND role='implements' AND change_key=?1 ORDER BY 1";

/// Read every row of `g_change`, in column order and key order.
const ALL_CHANGES: &str = "SELECT scope_key,change_key,ticket_uuid,declaration_heads FROM g_change ORDER BY scope_key,change_key";

/// Read every row of `g_change_issue`, in column order and key order.
const ALL_CHANGE_ISSUES: &str = "SELECT scope_key,payload_hash,change_key,relation_id,role,issue_key,issue_ticket,active FROM g_change_issue ORDER BY scope_key,payload_hash";

/// Write one row of `g_change_commit`.
const CHANGE_COMMIT: &str = "INSERT INTO g_change_commit(scope_key,backend,repository_id,algorithm,oid,payload_hash,change_key) VALUES(?1,?2,?3,?4,?5,?6,?7)";

/// Write one row of `g_change_point`.
const CHANGE_POINT: &str = "INSERT INTO g_change_point(scope_key,payload_hash,change_key,relation_id,active,member_kind,compartment_id,compartment_store,member_ref) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)";

/// Read every row of `g_change_commit`, in key order.
const ALL_CHANGE_COMMITS: &str = "SELECT scope_key,backend,repository_id,algorithm,oid,payload_hash,change_key FROM g_change_commit ORDER BY scope_key,backend,repository_id,algorithm,oid,payload_hash";

/// Write one row of `g_change_supersedes`: a withdrawal and the point that it withdraws.
const CHANGE_SUPERSEDES: &str =
    "INSERT INTO g_change_supersedes(scope_key,successor,predecessor) VALUES('combined',?1,?2)";

/// Read every row of `g_change_supersedes`, in key order.
const ALL_CHANGE_SUPERSEDES: &str = "SELECT scope_key,successor,predecessor FROM g_change_supersedes ORDER BY scope_key,successor,predecessor";

/// Read the heads of the points of one relation ID: each point that no withdrawal names,
/// with its active flag, its carrier and its K.
const POINT_HEADS: &str = "SELECT DISTINCT p.payload_hash,p.active,r.carrier_hash,r.target_k FROM g_change_point p JOIN g_change_record r ON r.scope_key='combined' AND r.payload_hash=p.payload_hash AND r.record_kind='change_point' AND r.status='valid' WHERE p.scope_key='combined' AND p.relation_id=?1 AND NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.predecessor=p.payload_hash) ORDER BY 1";

/// Read every row of `g_change_point`, in key order.
const ALL_CHANGE_POINTS: &str = "SELECT scope_key,payload_hash,change_key,relation_id,active,member_kind,compartment_id,compartment_store,member_ref FROM g_change_point ORDER BY scope_key,payload_hash,member_kind,member_ref";

/// The rule of the guard of the tables that stay empty for `g_change_commit`.
///
/// Each row must be of the combined scope, and of a Git commit of a declared Git entry or
/// of a check-in of the native history of this repository, and name a change and a stored
/// version. The full proof replays each row, and this rule finds a row that names
/// nothing.
pub(super) const CHANGE_COMMIT_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_change_commit m WHERE m.scope_key<>'combined' OR NOT ((m.backend='git' AND EXISTS(SELECT 1 FROM g_compartment g WHERE g.scope_key='combined' AND g.compartment_id=m.repository_id AND g.backend='git')) OR (m.backend='native' AND m.repository_id=(SELECT value FROM config WHERE name='project-code'))) OR NOT EXISTS(SELECT 1 FROM g_change c WHERE c.scope_key='combined' AND c.change_key=m.change_key) OR NOT EXISTS(SELECT 1 FROM g_change_record r WHERE r.scope_key='combined' AND r.payload_hash=m.payload_hash AND r.record_kind='change_version' AND r.change_key=m.change_key))";

/// The fixed-cost rule of `g_source_location`, which each write runs. It is true when a
/// row belongs to no owner, names no declared Git entry, or holds a common Git directory
/// other than that of a location of the same entry (SRC-09). The full proof checks each row
/// whole in `WriteTransaction::admit_locations`. The table keys a root once for each owner.
pub(super) const SOURCE_LOCATION_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_source_location l WHERE NOT EXISTS(SELECT 1 FROM g_local_owner o WHERE o.owner_id=l.owner_id) OR NOT EXISTS(SELECT 1 FROM g_compartment c WHERE c.scope_key='combined' AND c.compartment_id=l.registry_id AND c.backend='git' AND c.declaration_payload IS NOT NULL) OR EXISTS(SELECT 1 FROM g_source_location m WHERE m.owner_id=l.owner_id AND m.registry_id=l.registry_id AND m.common_dir_hex IS NOT l.common_dir_hex))";

/// The fixed-cost rule of `g_git_checkout`, which each write runs. It is true when a row
/// names no root of a location of its entry and owner (SRC-10).
pub(super) const GIT_CHECKOUT_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_git_checkout g WHERE typeof(g.path)<>'text' OR NOT EXISTS(SELECT 1 FROM g_source_location l WHERE l.owner_id=g.owner_id AND l.registry_id=g.git_registry_id AND l.root_path_hex=lower(hex(CAST(g.path AS BLOB)))))";

/// The rule of the guard of the tables that stay empty for `g_change_point`.
///
/// Each row must be of the combined scope and of a member kind of this build, and name a
/// change and a stored point. A row of a withdrawal, which `g_change_supersedes` names as a
/// successor, is not active, and each other row is active. The full proof replays each row,
/// and this rule finds a row that names nothing.
pub(super) const CHANGE_POINT_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_change_point m WHERE m.scope_key<>'combined' OR m.active IS NOT (NOT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key='combined' AND s.successor=m.payload_hash)) OR m.member_kind NOT IN('version','checkin','state') OR NOT EXISTS(SELECT 1 FROM g_change c WHERE c.scope_key='combined' AND c.change_key=m.change_key) OR NOT EXISTS(SELECT 1 FROM g_change_record r WHERE r.scope_key='combined' AND r.payload_hash=m.payload_hash AND r.record_kind='change_point' AND r.change_key=m.change_key))";

/// The rule of the guard of the tables that stay empty for `g_change_supersedes`.
///
/// Each row names a withdrawal of a point as its successor and an active point of the same
/// change and relation ID as its predecessor. The full proof replays each row.
pub(super) const CHANGE_SUPERSEDES_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_change_supersedes s WHERE s.scope_key<>'combined' OR NOT EXISTS(SELECT 1 FROM g_change_point a JOIN g_change_point b ON b.scope_key='combined' AND b.payload_hash=s.predecessor AND b.change_key=a.change_key AND b.relation_id=a.relation_id AND b.active=1 WHERE a.scope_key='combined' AND a.payload_hash=s.successor AND a.active=0))";

/// Find a row of `g_change_done` that names no done mark of its change, for the checks of
/// each command. The full proof replays each row.
pub(super) const CHANGE_DONE_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_change_done d WHERE d.scope_key<>'combined' OR NOT EXISTS(SELECT 1 FROM g_change c WHERE c.scope_key='combined' AND c.change_key=d.change_key) OR NOT EXISTS(SELECT 1 FROM g_change_record r WHERE r.scope_key='combined' AND r.payload_hash=d.payload_hash AND r.record_kind='change_done' AND r.change_key=d.change_key))";

/// Find a row of `g_change_issue` that names no link of a change to a task, for the checks
/// of each command. The full proof replays each row.
pub(super) const CHANGE_ISSUE_RULE: &str = "SELECT EXISTS(SELECT 1 FROM g_change_issue i WHERE i.scope_key<>'combined' OR i.role NOT IN('planned_for','implements') OR i.active IS NOT 1 OR NOT EXISTS(SELECT 1 FROM g_change c WHERE c.scope_key='combined' AND c.change_key=i.change_key) OR NOT EXISTS(SELECT 1 FROM ticket k WHERE k.tkt_uuid=i.issue_ticket AND k.gossil_kind='task'))";

/// Read the RID and the private flag of a check-in by its hash.
const CHECKIN_ROW: &str = "SELECT b.rid,EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid) FROM blob b JOIN event e ON e.objid=b.rid AND e.type='ci' WHERE b.uuid=?1";

/// Read the hash of each parent of a check-in, the primary parent first.
const PARENTS_OF: &str = "SELECT b.uuid FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 ORDER BY p.isprim DESC,b.uuid";

/// Read the reference of each version of one change by its K.
const STORED_VERSIONS: &str = "SELECT carrier_hash,payload_hash FROM g_change_record WHERE scope_key='combined' AND record_kind='change_version' AND target_k=?1 AND status='valid' ORDER BY carrier_hash";

/// Read the key and the declaration heads of the change of one K.
const CHANGE_OF_TICKET: &str = "SELECT change_key,declaration_heads FROM g_change WHERE scope_key='combined' AND ticket_uuid=?1";

/// Read the task of each active `planned_for` link of one change by its key.
pub(super) const LINKED_TO: &str = "SELECT DISTINCT issue_key FROM g_change_issue WHERE scope_key='combined' AND role='planned_for' AND active=1 AND change_key=?1 ORDER BY 1";

/// Read the hash of each carrier on a K whose Julian date is within about one second of
/// the newest. The writer parses the D cards of these carriers to find the newest exactly.
const NEWEST_CARRIERS: &str = "SELECT b.uuid FROM attachment a JOIN blob b ON b.rid=a.attachid WHERE a.target=?1 AND a.mtime>=(SELECT max(mtime) FROM attachment WHERE target=?1)-0.00002 ORDER BY b.rid";

/// Read the K of a task by its Gest ID, which the column `gest_id` holds as a JSON string.
const TASK_TICKET: &str =
    "SELECT tkt_uuid FROM ticket WHERE gest_id=?1 AND gossil_kind='task' ORDER BY tkt_uuid";

/// Read the RID and the native name of each artifact of one ticket, the creation first.
const TICKET_ARTIFACTS: &str = "SELECT b.rid,b.uuid FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname=?1 ORDER BY b.rid";

/// The refusal of a stored `g_change` or `g_change_issue` row that differs from the replay
/// of the records.
const CHANGES_DIFFER: &str = "stored change rows differ from the record carriers";

/// Give the value of the column `declaration_heads` of `g_change` for a change of one
/// declaration, which is the JSON array of its payload hash.
/// # Arguments
/// * `payload` - The payload hash of the declaration.
/// # Returns
/// The JSON text, such as `["ab…"]`.
pub(super) fn declaration_heads(payload: &str) -> String {
    serde_json::Value::Array(vec![serde_json::Value::String(payload.to_owned())]).to_string()
}

/// Refuse an exact state reference that does not name a state of its ticket (ENC-05).
///
/// The state of a private record has the scope `combined`. Each contributor is an artifact
/// of the ticket, written before the record when `before` gives its RID, and the creation
/// is one of them. Each alias group holds one name, because each artifact has one name.
/// # Arguments
/// * `state` - The state.
/// * `artifacts` - The RID and the native name of each artifact of the ticket, the
///   creation first.
/// * `before` - The RID of the carrier of the record, or `None` for a record not yet
///   stored, whose ticket holds only stored artifacts.
/// * `what` - The field, for the refusal.
/// # Returns
/// Success when the state names a state of the ticket.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_state(
    state: &EntityState,
    artifacts: &[(i64, String)],
    before: Option<i64>,
    what: &str,
) -> Result<(), StorageError> {
    let refuse = |why: String| {
        Err(StorageError::state(format!(
            "the {what} of the ticket {} {why}",
            state.ticket_uuid
        )))
    };
    if state.scope != Scope::Combined {
        return refuse(
            "has the scope shared, but a private record names the combined state".into(),
        );
    }
    let Some((_, creation)) = artifacts.first() else {
        return refuse("names a ticket that the repository does not hold".into());
    };
    if !state.contributor_ids.contains(creation) {
        return refuse(format!("leaves out the creation {creation} of its ticket"));
    }
    for name in &state.contributor_ids {
        let held = artifacts
            .iter()
            .any(|(rid, hash)| hash == name && before.is_none_or(|before| *rid < before));
        if !held {
            return refuse(format!(
                "names {name}, which is no artifact of its ticket stored before the record"
            ));
        }
    }
    let mut groups = state.alias_groups.clone();
    groups.sort();
    let mut single: Vec<Vec<String>> = state
        .contributor_ids
        .iter()
        .map(|name| vec![name.clone()])
        .collect();
    single.sort();
    if groups != single {
        return refuse(
            "has an alias group of more than one name, which no artifact of Gossil has".into(),
        );
    }
    Ok(())
}

/// The facts of the ticket of a record that the rules of a change need.
pub(super) struct TicketFacts<'a> {
    /// The Gest ID of the entity of the ticket.
    pub(super) key: &'a str,
    /// The K of the ticket.
    pub(super) ticket: &'a str,
    /// The repository ID of the host.
    pub(super) host: &'a str,
    /// The RID and the native name of each artifact of the ticket, the creation first.
    pub(super) artifacts: &'a [(i64, String)],
    /// The RID of the carrier of the record, or `None` for a record not yet stored.
    pub(super) before: Option<i64>,
}

/// Refuse a `logical_change` declaration that this build does not write (CHANGE-01,
/// CHANGE-06, SRC-06).
///
/// The declaration names its own entity and the host, which is no registry entry. Its
/// state names a state of its ticket. Its source is the native history of the host or a
/// declared Git entry, it has no planned base, and it replaces nothing.
/// # Arguments
/// * `change` - The declaration.
/// * `ticket` - The facts of its ticket.
/// * `registry` - Whether the entity is a registry entry, which holds `gossil_declaration`
///   or `gossil_paths`.
/// * `git` - The registry ID of each declared Git entry.
/// # Returns
/// The source of the declaration.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_change(
    change: &LogicalChange,
    ticket: &TicketFacts<'_>,
    registry: bool,
    git: &BTreeSet<String>,
) -> Result<Source, StorageError> {
    let id = &change.change_id;
    if id.key != ticket.key || id.repository_id != ticket.host || id.ticket_uuid != ticket.ticket {
        return Err(StorageError::state(format!(
            "the logical change on the ticket {} names another entity or repository",
            ticket.ticket
        )));
    }
    if registry {
        return Err(StorageError::state(format!(
            "the registry entry {} cannot also be a logical change (SRC-02)",
            ticket.key
        )));
    }
    check_state(
        &change.entity_state,
        ticket.artifacts,
        ticket.before,
        "entity_state",
    )?;
    let known = change
        .source_repository
        .as_ref()
        .filter(|source| match source.backend {
            Backend::Native => source.repository_id == ticket.host,
            Backend::Git => git.contains(&source.repository_id),
        });
    let Some(source) = known else {
        return Err(StorageError::state(format!(
            "the logical change {} names no source of this repository: this build writes a change with the native history of the host or a registered Git repository as its source",
            ticket.key
        )));
    };
    if change.planned_base.is_some() || !change.supersedes.is_empty() {
        return Err(StorageError::state(format!(
            "the logical change {} has a planned base or replaces a declaration, which this build does not write",
            ticket.key
        )));
    }
    Ok(source.clone())
}

/// Refuse a `planned_for` link that this build does not write (CHANGE-02, CHANGE-06).
///
/// The link names its own change and the declaration of that change. Its issue is a task
/// of the host, and its state names a state of that task. It is active and replaces
/// nothing.
/// # Arguments
/// * `link` - The link.
/// * `ticket` - The facts of the ticket of the change.
/// * `declaration` - The declaration of the change, or `None` when it has none.
/// * `task` - The Gest ID and the artifacts of the task that the link names, or `None`
///   when no task has its K.
/// # Returns
/// Success when the link follows each rule.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_link(
    link: &PlannedForLink,
    ticket: &TicketFacts<'_>,
    declaration: Option<&RecordRef>,
    task: Option<(&str, &[(i64, String)])>,
) -> Result<(), StorageError> {
    let id = &link.change_id;
    if id.key != ticket.key || id.repository_id != ticket.host || id.ticket_uuid != ticket.ticket {
        return Err(StorageError::state(format!(
            "the planned_for link on the ticket {} names another entity or repository",
            ticket.ticket
        )));
    }
    if declaration != Some(&link.declaration) {
        return Err(StorageError::state(format!(
            "the planned_for link of the change {} names no declaration of that change",
            ticket.key
        )));
    }
    let issue = &link.issue;
    let Some((_, artifacts)) =
        task.filter(|(key, _)| *key == issue.key && issue.repository_id == ticket.host)
    else {
        return Err(StorageError::state(format!(
            "the planned_for link of the change {} names the task {}, which this repository does not hold",
            ticket.key, issue.key
        )));
    };
    check_state(&link.issue_state, artifacts, ticket.before, "issue_state")?;
    if !link.active || !link.supersedes.is_empty() {
        return Err(StorageError::state(format!(
            "the planned_for link of the change {} is withdrawn or replaces a link, which this build does not write",
            ticket.key
        )));
    }
    Ok(())
}

/// Refuse a record whose `change_id` does not name the change of its ticket.
/// # Arguments
/// * `id` - The `change_id` of the record.
/// * `ticket` - The facts of the ticket of the change.
/// * `kind` - The record kind, for the refusal.
/// # Returns
/// Success when the record names its own change in the host.
/// # Errors
/// Refuses another entity or repository.
fn check_change_id(
    id: &crate::change_record::EntityId,
    ticket: &TicketFacts<'_>,
    kind: &str,
) -> Result<(), StorageError> {
    if id.key != ticket.key || id.repository_id != ticket.host || id.ticket_uuid != ticket.ticket {
        return Err(StorageError::state(format!(
            "the {kind} on the ticket {} names another entity or repository",
            ticket.ticket
        )));
    }
    Ok(())
}

/// The facts of the check-in that a native `change_version` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NativeCommit {
    /// The RID of the check-in.
    pub(super) rid: i64,
    /// The branch of the check-in, or `None` when it has none.
    pub(super) branch: Option<String>,
    /// The hash of each parent of the check-in in `plink`, the primary parent first.
    pub(super) parents: Vec<String>,
}

/// Refuse a native `change_version` that this build does not write (CHANGE-06, COMP-02,
/// COMP-T17).
///
/// `gos v commit --change` writes it for the check-in of the code that the commit records.
/// So the commit names a check-in of the code, public or private, on no branch of a
/// compartment, stored before the version. The check-in has at most one parent, and the
/// actual parents are exactly that parent.
/// # Arguments
/// * `version` - The version, whose source is the native history of the host.
/// * `key` - The key of the change, for the refusal.
/// * `before` - The RID of the carrier of the version, or `None` for a version not yet
///   stored.
/// * `native` - The facts of the check-in of the commit, or `None` when no check-in has its
///   hash.
/// # Returns
/// Success when the version follows each rule.
/// # Errors
/// Refuses the first broken rule.
fn check_native_version(
    version: &ChangeVersion,
    key: &str,
    before: Option<i64>,
    native: Option<&NativeCommit>,
) -> Result<(), StorageError> {
    let oid = &version.commit.oid;
    let refuse = |why: String| {
        Err(StorageError::state(format!(
            "a change_version of the change {key} names the check-in {oid}, {why}"
        )))
    };
    let Some(facts) = native.filter(|facts| before.is_none_or(|before| facts.rid < before)) else {
        return refuse("which is no check-in stored before the version".into());
    };
    if facts
        .branch
        .as_deref()
        .is_some_and(|branch| branch.starts_with(super::compartment_branch::PREFIX))
    {
        return refuse(
            "which is a check-in C of a compartment, and a native version names a check-in of the code"
                .into(),
        );
    }
    if facts.parents.len() > 1 {
        return refuse(
            "which has more than one parent, and this build writes a native version only of a check-in with one parent"
                .into(),
        );
    }
    let named: Vec<&str> = version
        .actual_parents
        .iter()
        .map(|parent| parent.oid.as_str())
        .collect();
    if named != facts.parents {
        return refuse(format!(
            "with the actual parents [{}], but the check-in has the parents [{}]",
            named.join(", "),
            facts.parents.join(", ")
        ));
    }
    Ok(())
}

/// Refuse a `change_version` that this build does not write (CHANGE-06, SRC-08, COMP-08).
///
/// The version names its own change, which has a declaration with a source. A version of a
/// Git source names a commit and actual parents of that source, with the algorithm of the
/// object format of its registry entry. A version of the native history names a check-in
/// of the code, by the rules of [`check_native_version`]. It has no resolution, and it
/// replaces nothing.
/// # Arguments
/// * `version` - The version.
/// * `ticket` - The facts of the ticket of the change.
/// * `change` - The declaration and the source of the change, or `None` when it has none.
/// * `formats` - The object format of each declared Git entry, by its registry ID.
/// * `native` - For a version of the native history, the facts of the check-in of its
///   commit, or `None` when no check-in has its hash.
/// # Returns
/// Success when the version follows each rule.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_version(
    version: &ChangeVersion,
    ticket: &TicketFacts<'_>,
    change: Option<&Source>,
    formats: &BTreeMap<String, ObjectFormat>,
    native: Option<&NativeCommit>,
) -> Result<(), StorageError> {
    check_change_id(&version.change_id, ticket, "change_version")?;
    let Some(source) = change else {
        return Err(StorageError::state(format!(
            "the change_version of the change {} comes before the declaration of its change",
            ticket.key
        )));
    };
    if version.resolution.is_some() || !version.supersedes.is_empty() {
        return Err(StorageError::state(format!(
            "a change_version of the change {} has a resolution or replaces a version, which this build does not write",
            ticket.key
        )));
    }
    if source.backend == Backend::Native {
        // The form of a native commit reference ties its algorithm to the length of its
        // hash, so the source is the one fact left to compare.
        let fits = |commit: &CommitRef| commit.source_repository == *source;
        if !fits(&version.commit) || !version.actual_parents.iter().all(fits) {
            return Err(StorageError::state(format!(
                "a change_version of the change {} names a commit of another source than its change (SRC-08)",
                ticket.key
            )));
        }
        return check_native_version(version, ticket.key, ticket.before, native);
    }
    let algorithm = match formats.get(&source.repository_id) {
        Some(ObjectFormat::Sha1) if source.backend == Backend::Git => CommitAlgorithm::Sha1,
        Some(ObjectFormat::Sha256) if source.backend == Backend::Git => CommitAlgorithm::Sha256,
        _ => {
            return Err(StorageError::state(format!(
                "a change_version of the change {} names a Git commit, but the source of the change is no declared Git entry",
                ticket.key
            )));
        }
    };
    let fits =
        |commit: &CommitRef| commit.source_repository == *source && commit.algorithm == algorithm;
    if !fits(&version.commit) || !version.actual_parents.iter().all(fits) {
        return Err(StorageError::state(format!(
            "a change_version of the change {} names a commit of another source or object format than its change (SRC-08)",
            ticket.key
        )));
    }
    Ok(())
}

/// The facts of one check-in that a `checkin` member of a point names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CheckinFacts {
    /// The RID of the check-in.
    pub(super) rid: i64,
    /// Whether the check-in is private.
    pub(super) private: bool,
    /// The branch of the check-in, or `None` when it has none.
    pub(super) branch: Option<String>,
}

/// The facts of the repository that the rules of a point need.
pub(super) struct PointFacts<'a> {
    /// Whether the change has a declaration stored before the point.
    pub(super) declared: bool,
    /// The reference of each version of the change stored before the point.
    pub(super) versions: &'a [RecordRef],
    /// The registry ID of each declared native compartment.
    pub(super) natives: &'a BTreeSet<String>,
    /// The facts of each check-in that a member names, by its hash, or `None` for a hash
    /// that names no check-in.
    pub(super) checkins: &'a BTreeMap<String, Option<CheckinFacts>>,
    /// The facts of each task, by its K.
    pub(super) tasks: &'a BTreeMap<String, TaskFacts>,
}

/// Refuse a `change_point` that this build does not write ("The point" of the compartment
/// addressing amendment, CHANGE-06, decisions 10 and 11).
///
/// The point names its own change, which has a declaration. Each `version` member is a
/// version of the same change stored before it. Each `checkin` member names a check-in
/// stored before the point: a check-in of the code, on no branch of a compartment, with the
/// project code of the host as its compartment, or a private check-in on the branch of a
/// declared native compartment. A compartment may give several members (COMP-T01). Each
/// `state` member names a task of the host once, with the Gest ID of its project and an
/// exact state of it. [`check_successor`] holds the rules of `active` and `supersedes`.
/// # Arguments
/// * `point` - The point.
/// * `ticket` - The facts of the ticket of the change.
/// * `facts` - The facts of the repository.
/// # Returns
/// Success when the point follows each rule.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_point(
    point: &ChangePoint,
    ticket: &TicketFacts<'_>,
    facts: &PointFacts<'_>,
) -> Result<(), StorageError> {
    check_change_id(&point.change_id, ticket, "change_point")?;
    let refuse = |why: String| {
        Err(StorageError::state(format!(
            "a change_point of the change {} {why}",
            ticket.key
        )))
    };
    if !facts.declared {
        return refuse("comes before the declaration of its change".into());
    }
    let mut tasks = BTreeSet::new();
    for member in &point.members {
        match member {
            Member::Version(reference) => {
                if !facts.versions.contains(reference) {
                    return refuse(format!(
                        "names the version {}, which is no version of the change stored before it",
                        reference.payload
                    ));
                }
            }
            Member::Checkin {
                compartment,
                checkin,
            } => {
                let held = facts.checkins.get(checkin).and_then(Option::as_ref);
                let stored =
                    held.filter(|held| ticket.before.is_none_or(|before| held.rid < before));
                let fits = if compartment == ticket.host {
                    // A check-in of the code, public or private, on no compartment branch.
                    stored.is_some_and(|held| {
                        !held.branch.as_deref().is_some_and(|branch| {
                            branch.starts_with(super::compartment_branch::PREFIX)
                        })
                    })
                } else if facts.natives.contains(compartment) {
                    stored.is_some_and(|held| {
                        held.private
                            && held
                                .branch
                                .as_deref()
                                .and_then(super::compartment_branch::compartment_id)
                                == Some(compartment.as_str())
                    })
                } else {
                    return refuse(format!(
                        "names the compartment {compartment}, which is neither the code nor a declared native compartment"
                    ));
                };
                if !fits {
                    return refuse(format!(
                        "names {checkin}, which is no check-in of the compartment {compartment} stored before the point"
                    ));
                }
            }
            Member::State { project, state } => {
                let task = facts
                    .tasks
                    .get(&state.ticket_uuid)
                    .filter(|task| task.key == state.key && state.repository_id == ticket.host);
                let Some(task) = task else {
                    return refuse(format!(
                        "names the task {}, which this repository does not hold",
                        state.key
                    ));
                };
                if task.project != *project {
                    return refuse(format!(
                        "names the task {} in the project {project}, which is not its project",
                        state.key
                    ));
                }
                if !tasks.insert(state.key.clone()) {
                    return refuse(format!("names the state of the task {} twice", state.key));
                }
                check_state(state, &task.artifacts, ticket.before, "state member")?;
            }
        }
    }
    Ok(())
}

/// The points of one relation ID, as the rules of a withdrawal need them.
#[derive(Clone, Debug)]
pub(super) struct PointFamily {
    /// The K of the change of the points.
    pub(super) change: String,
    /// The members of the first point, which each later record keeps.
    pub(super) members: Vec<Member>,
    /// Each head, a record that no withdrawal names, with its active flag.
    pub(super) heads: Vec<(RecordRef, bool)>,
}

/// Refuse a point whose `active` and `supersedes` this build does not write (CHANGE-06,
/// decision 11).
///
/// A new point is active, replaces nothing, and starts a relation ID that no other record
/// has. A withdrawal is not active, keeps the change and the members of its relation ID, and
/// names exactly the heads of that relation ID, which are active. So a withdrawal of a
/// withdrawn point, two withdrawals of one point and a cycle are refused.
/// # Arguments
/// * `point` - The point.
/// * `k` - The K of the carrier of the point.
/// * `key` - The key of the change, for the refusal.
/// * `family` - The earlier records of the relation ID of the point, or `None` when it has
///   none.
/// # Returns
/// Success when the point follows each rule.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_successor(
    point: &ChangePoint,
    k: &str,
    key: &str,
    family: Option<&PointFamily>,
) -> Result<(), StorageError> {
    let refuse = |why: String| {
        Err(StorageError::state(format!(
            "a change_point of the change {key} {why}"
        )))
    };
    let Some(family) = family else {
        if point.supersedes.is_empty() && point.active {
            return Ok(());
        }
        return refuse(format!(
            "with the relation ID {} replaces no stored point, or is not active, which this build does not write",
            point.relation_id
        ));
    };
    if point.supersedes.is_empty() {
        return refuse(format!(
            "has the relation ID {}, which another record has",
            point.relation_id
        ));
    }
    if point.active {
        return refuse(
            "replaces a point and is active, and this build writes only a withdrawal".into(),
        );
    }
    let same_members = point.members.len() == family.members.len()
        && point
            .members
            .iter()
            .all(|member| family.members.contains(member));
    if family.change != k || !same_members {
        return refuse(
            "withdraws a point of another change or with other members, and a withdrawal keeps the change and the members of the point (CHANGE-06)".into(),
        );
    }
    let named: BTreeSet<(&str, &str)> = point
        .supersedes
        .iter()
        .map(|head| (head.payload.as_str(), head.carrier.as_str()))
        .collect();
    let heads: BTreeSet<(&str, &str)> = family
        .heads
        .iter()
        .map(|(head, _)| (head.payload.as_str(), head.carrier.as_str()))
        .collect();
    if named != heads || named.len() != point.supersedes.len() {
        return refuse(format!(
            "does not name exactly the heads of the relation ID {}, so it names a point that is withdrawn already, or leaves a head out (CHANGE-06)",
            point.relation_id
        ));
    }
    if family.heads.iter().any(|(_, active)| !active) {
        return refuse(format!(
            "withdraws the relation ID {}, which is withdrawn already",
            point.relation_id
        ));
    }
    Ok(())
}

/// Refuse a `change_done` that this build does not write (CHANGE-06, COMP-04).
///
/// The done mark names its own change, which has a declaration and no done mark stored
/// before it. Its versions are exactly the versions of the change stored before it, so a
/// change with no version gets a done mark with an empty set (COMP-T21).
/// # Arguments
/// * `done` - The done mark.
/// * `ticket` - The facts of the ticket of the change.
/// * `declared` - Whether the change has a declaration stored before the done mark.
/// * `versions` - The reference of each version of the change stored before it.
/// * `earlier` - Whether the change has a done mark stored before it.
/// # Returns
/// Success when the done mark follows each rule.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_done(
    done: &ChangeDone,
    ticket: &TicketFacts<'_>,
    declared: bool,
    versions: &[RecordRef],
    earlier: bool,
) -> Result<(), StorageError> {
    check_change_id(&done.change_id, ticket, "change_done")?;
    let refuse = |why: &str| {
        Err(StorageError::state(format!(
            "a change_done of the change {} {why}",
            ticket.key
        )))
    };
    if !declared {
        return refuse("comes before the declaration of its change");
    }
    if earlier {
        return refuse(
            "follows another done mark of the change, and a change has one, since a done mark is final (COMP-04)",
        );
    }
    let named: BTreeSet<(&str, &str)> = done
        .versions
        .iter()
        .map(|version| (version.payload.as_str(), version.carrier.as_str()))
        .collect();
    let held: BTreeSet<(&str, &str)> = versions
        .iter()
        .map(|version| (version.payload.as_str(), version.carrier.as_str()))
        .collect();
    if named != held {
        return refuse("does not name exactly the versions of the change stored before it");
    }
    Ok(())
}

/// The facts of the repository that the rules of an `implements` link need.
pub(super) struct ImplementsFacts<'a> {
    /// The versions of the done mark of the change stored before the link, or `None` when
    /// the change has no done mark before it.
    pub(super) done: Option<&'a [RecordRef]>,
    /// The Gest ID and the artifacts of the task that the link names, or `None` when no task
    /// has its K.
    pub(super) task: Option<(&'a str, &'a [(i64, String)])>,
    /// The Gest ID of each task that a `planned_for` link of the change names.
    pub(super) linked: &'a BTreeSet<String>,
    /// The Gest ID of each task that an `implements` link of the change before this one
    /// names.
    pub(super) implemented: &'a BTreeSet<String>,
}

/// Refuse an `implements` link that this build does not write (CHANGE-05, CHANGE-06,
/// COMP-04).
///
/// The link names its own change, which has a done mark stored before it, and exactly the
/// versions of that done mark, which are not empty. Its issue is a task of the host that a
/// `planned_for` link of the change names, with no other `implements` link to it, and its
/// state names a state of that task. It is active and replaces nothing.
/// # Arguments
/// * `link` - The link.
/// * `ticket` - The facts of the ticket of the change.
/// * `facts` - The facts of the repository.
/// # Returns
/// Success when the link follows each rule.
/// # Errors
/// Refuses the first broken rule.
pub(super) fn check_implements(
    link: &ImplementsLink,
    ticket: &TicketFacts<'_>,
    facts: &ImplementsFacts<'_>,
) -> Result<(), StorageError> {
    check_change_id(&link.change_id, ticket, "implements link")?;
    let refuse = |why: String| {
        Err(StorageError::state(format!(
            "the implements link of the change {} {why}",
            ticket.key
        )))
    };
    let Some(done) = facts.done else {
        return refuse("comes before the done mark of its change".into());
    };
    let named: BTreeSet<(&str, &str)> = link
        .versions
        .iter()
        .map(|version| (version.payload.as_str(), version.carrier.as_str()))
        .collect();
    let finished: BTreeSet<(&str, &str)> = done
        .iter()
        .map(|version| (version.payload.as_str(), version.carrier.as_str()))
        .collect();
    if named != finished {
        return refuse("does not name exactly the versions of the done mark of the change".into());
    }
    let issue = &link.issue;
    let Some((_, artifacts)) = facts
        .task
        .filter(|(key, _)| *key == issue.key && issue.repository_id == ticket.host)
    else {
        return refuse(format!(
            "names the task {}, which this repository does not hold",
            issue.key
        ));
    };
    if !facts.linked.contains(&issue.key) {
        return refuse(format!(
            "names the task {}, for which the change was not planned",
            issue.key
        ));
    }
    if facts.implemented.contains(&issue.key) {
        return refuse(format!(
            "names the task {}, which another implements link of the change names",
            issue.key
        ));
    }
    check_state(&link.issue_state, artifacts, ticket.before, "issue_state")?;
    if !link.active || !link.supersedes.is_empty() {
        return refuse("is withdrawn or replaces a link, which this build does not write".into());
    }
    Ok(())
}

/// Refuse a relation ID that another record of the replay has (CHANGE-06).
/// # Arguments
/// * `relations` - The relation ID of each link and point of the replay so far.
/// * `id` - The relation ID of the next record.
/// # Returns
/// Success when no other record has the ID, after the ID joins the set.
/// # Errors
/// Refuses an ID that another record has.
fn unique_relation(relations: &mut BTreeSet<String>, id: &str) -> Result<(), StorageError> {
    if relations.insert(id.to_owned()) {
        Ok(())
    } else {
        Err(StorageError::state(format!(
            "two records share the relation ID {id}"
        )))
    }
}

/// Refuse a done mark whose `implements` links do not match the tasks of its change
/// (COMP-04, COMP-T21).
///
/// A done mark with a version has an `implements` link to each task that a `planned_for`
/// link of the change names, and to no other. A done mark with no version has no link.
/// # Arguments
/// * `key` - The key of the change.
/// * `finished` - The versions of the done mark.
/// * `linked` - The task of each `planned_for` link of the change.
/// * `implemented` - The task of each `implements` link of the change.
/// # Returns
/// Success when the links match.
/// # Errors
/// Refuses links that do not match.
pub(super) fn check_complete(
    key: &str,
    finished: &[RecordRef],
    linked: &BTreeSet<String>,
    implemented: &BTreeSet<String>,
) -> Result<(), StorageError> {
    let matched = if finished.is_empty() {
        implemented.is_empty()
    } else {
        implemented == linked
    };
    if matched {
        Ok(())
    } else {
        Err(StorageError::state(format!(
            "the done mark of the change {key} does not have an implements link to exactly each task of the change"
        )))
    }
}

/// Give the derived `g_change_done` row of a done mark, in column order.
///
/// The column `versions` holds the JSON array of the payload hash of each finished version,
/// in byte order.
/// # Arguments
/// * `done` - The done mark.
/// * `payload` - The payload hash of the done mark.
/// * `key` - The key of the change.
/// # Returns
/// The row.
pub(super) fn done_row(done: &ChangeDone, payload: &str, key: &str) -> Vec<Value> {
    let mut versions: Vec<serde_json::Value> = done
        .versions
        .iter()
        .map(|version| serde_json::Value::String(version.payload.clone()))
        .collect();
    versions.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    vec![
        Value::Text("combined".into()),
        Value::Text(payload.into()),
        Value::Text(key.into()),
        Value::Text(serde_json::Value::Array(versions).to_string()),
    ]
}

/// Give the derived `g_change_issue` row of a link, in column order.
/// # Arguments
/// * `payload` - The payload hash of the link.
/// * `key` - The key of the change.
/// * `relation` - The relation ID of the link.
/// * `role` - `planned_for` or `implements`.
/// * `issue` - The task of the link.
/// # Returns
/// The row.
fn issue_row(
    payload: &str,
    key: &str,
    relation: &str,
    role: &str,
    issue: &crate::change_record::EntityId,
) -> Vec<Value> {
    vec![
        Value::Text("combined".into()),
        Value::Text(payload.into()),
        Value::Text(key.into()),
        Value::Text(relation.into()),
        Value::Text(role.into()),
        Value::Text(issue.key.clone()),
        Value::Text(issue.ticket_uuid.clone()),
        Value::Integer(1),
    ]
}

/// Give the derived `g_change_commit` row of a version, in column order.
/// # Arguments
/// * `version` - The version.
/// * `payload` - The payload hash of the version.
/// * `key` - The key of the change.
/// # Returns
/// The row.
pub(super) fn commit_row(version: &ChangeVersion, payload: &str, key: &str) -> Vec<Value> {
    let commit = &version.commit;
    let algorithm = commit.algorithm.as_str();
    let backend = commit.source_repository.backend.as_str();
    vec![
        Value::Text("combined".into()),
        Value::Text(backend.into()),
        Value::Text(commit.source_repository.repository_id.clone()),
        Value::Text(algorithm.into()),
        Value::Text(commit.oid.clone()),
        Value::Text(payload.into()),
        Value::Text(key.into()),
    ]
}

/// The kind, the compartment and its store, and the reference of one member of a point.
type MemberRow<'a> = (&'static str, Option<(&'a str, &'static str)>, String);

/// Give the derived `g_change_point` rows of a point, one for each member, in key order.
///
/// The `member_ref` of a version is the payload hash of the version, of a check-in its
/// hash, and of a state the Gest ID of the task.
/// # Arguments
/// * `point` - The point.
/// * `payload` - The payload hash of the point.
/// * `key` - The key of the change.
/// # Returns
/// The rows, in column order.
pub(super) fn point_rows(point: &ChangePoint, payload: &str, key: &str) -> Vec<Vec<Value>> {
    let mut rows: Vec<MemberRow<'_>> = point
        .members
        .iter()
        .map(|member| match member {
            Member::Version(reference) => ("version", None, reference.payload.clone()),
            Member::Checkin {
                compartment,
                checkin,
            } => (
                "checkin",
                Some((compartment.as_str(), "native")),
                checkin.clone(),
            ),
            Member::State { project, state } => {
                ("state", Some((project.as_str(), "gest")), state.key.clone())
            }
        })
        .collect();
    rows.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
    rows.into_iter()
        .map(|(kind, compartment, reference)| {
            let (id, store) = match compartment {
                Some((id, store)) => (Value::Text(id.into()), Value::Text(store.into())),
                None => (Value::Null, Value::Null),
            };
            vec![
                Value::Text("combined".into()),
                Value::Text(payload.into()),
                Value::Text(key.into()),
                Value::Text(point.relation_id.clone()),
                Value::Integer(i64::from(point.active)),
                Value::Text(kind.into()),
                id,
                store,
                Value::Text(reference),
            ]
        })
        .collect()
}

/// One record reference: the carrier and the payload, both SHA3-256 names (ENC-04).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordReference {
    /// The SHA3-256 name of the carrier attachment.
    pub carrier: String,
    /// The SHA3-256 name of the payload.
    pub payload: String,
}

/// One row of `g_source_location`, a local path of a registered Git repository (SRC-09).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLocation {
    /// A local random ID, 32 characters from `[k-z]`.
    pub location_id: String,
    /// The registry ID of a declared entry with the backend `git`.
    pub registry_id: String,
    /// The lowercase hex of the absolute native bytes of the worktree root.
    pub root_path_hex: String,
    /// The lowercase hex of the absolute native bytes of the common Git directory.
    pub common_dir_hex: String,
    /// The device of the root directory, as decimal text.
    pub device: String,
    /// The inode of the root directory, as decimal text.
    pub inode: String,
}

impl SourceLocation {
    /// Give the root of the location as a path.
    /// # Returns
    /// The path that the native bytes of [`Self::root_path_hex`] name, or `None` when
    /// the text is not lowercase hex of whole bytes.
    pub fn root_path(&self) -> Option<std::path::PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        let bytes = from_hex(&self.root_path_hex)?;
        Some(std::path::PathBuf::from(std::ffi::OsStr::from_bytes(
            &bytes,
        )))
    }
}

/// One row of `g_git_checkout`, the default location of a registry entry (SRC-10).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultLocation {
    /// The registry ID of the entry.
    pub registry_id: String,
    /// The UTF-8 root of one location of the same entry.
    pub path: String,
}

/// Ask for one private write of entities, records and local registry rows.
///
/// No field grants owner authority.
pub struct PrivateRecordWrite<'a> {
    /// The complete creation artifact of each new artifact entity, as
    /// [`crate::gest_ticket::artifact_creation_bytes`] or
    /// [`crate::gest_ticket::registry_creation_bytes`] emits it.
    pub entities: &'a [Vec<u8>],
    /// The records to store. Each targets an artifact entity that the repository holds
    /// or that `entities` holds.
    pub records: &'a [Record],
    /// The earliest D card of a new carrier. A carrier on a K whose latest D card is not
    /// earlier gets that D card plus one nanosecond (ENC-07).
    pub date: NativeDate,
    /// The login of the local user, for the U card of each carrier.
    pub user: &'a str,
    /// The new rows of `g_source_location`.
    pub locations: &'a [SourceLocation],
    /// The new rows of `g_git_checkout`.
    pub defaults: &'a [DefaultLocation],
}

/// One registry entry, as `gos v source list` prints it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEntry {
    /// The registry ID, the Gest ID of the entity.
    pub registry_id: String,
    /// The label, the title of the entity.
    pub label: String,
    /// The backend of the declaration, `git` or `native`.
    pub backend: String,
    /// The role of the compartment, `code` for `git` and `agentic` for `native`.
    pub role: String,
    /// The path patterns of a native compartment, in order, or `None` for a Git entry.
    pub paths: Option<Vec<String>>,
    /// The object format of a Git entry, such as `sha1`.
    pub object_format: Option<String>,
    /// The K of the entity.
    pub ticket: String,
    /// The payload hash of the declaration.
    pub declaration: String,
    /// The anchor commits of the declaration, sorted.
    pub anchors: Vec<String>,
    /// Each location of the entry on this machine, in the order of its ID.
    pub locations: Vec<SourceLocation>,
    /// The root of the default location of the entry, the `path` of its row of
    /// `g_git_checkout`, or `None` when the entry has no default (SRC-10).
    pub default_path: Option<String>,
    /// The location ID and the change key of each location of the entry that has a current
    /// change, in the order of the location ID (SRC-11).
    pub currents: Vec<(String, String)>,
    /// Whether `gos v source publish` published the entry, whose ticket is then public.
    pub shared: bool,
}

/// One compartment, as `gos v compartment list` and `show` print it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompartmentEntry {
    /// The name: `main`, `issues` or the label of a registry entry.
    pub name: String,
    /// The ID: the project code for `main`, the Gest ID of the project for `issues`, and
    /// the registry ID of a registry entry.
    pub id: String,
    /// The role, such as `code`, `agentic` or `issues`.
    pub role: String,
    /// The store, `native`, `git` or `gest`.
    pub store: String,
    /// The privacy, `shared` or `private` (D2). Only `main` is shared in this build.
    pub privacy: String,
    /// The K of the registry ticket, or `None` for `main` and `issues`.
    pub ticket: Option<String>,
    /// The path patterns of a native compartment, or `None` for every other compartment.
    pub paths: Option<Vec<String>>,
}

/// The facts of one admitted record carrier that the full proof keeps.
pub(super) struct RecordFact {
    /// The RID of the carrier.
    pub(super) carrier_rid: i64,
    /// The native name of the carrier.
    pub(super) carrier_hash: String,
    /// The receipt of the carrier.
    pub(super) receipt: i64,
    /// The RID of the payload.
    pub(super) payload_rid: i64,
    /// The native name of the payload.
    pub(super) payload_hash: String,
    /// The receipt of the payload.
    pub(super) payload_receipt: i64,
}

/// What the admission of the records gives the rest of the proof.
pub(super) struct AdmittedRecords {
    /// The facts of each carrier, in RID order.
    pub(super) facts: Vec<RecordFact>,
    /// The expected `g_compartment` row of each declared registry entry.
    pub(super) compartments: Vec<Vec<Value>>,
    /// The K and the source of each change, by its key.
    pub(super) changes: BTreeMap<String, (String, Source)>,
    /// The registry ID of each published Git entry.
    pub(super) published: BTreeSet<String>,
    /// The RID of each artifact of a published Git entry, its creation, its payload and
    /// its carrier, sorted.
    pub(super) published_rids: Vec<i64>,
}

/// Write bytes as lowercase hex.
/// # Arguments
/// * `bytes` - The bytes.
/// # Returns
/// Two lowercase hex digits for each byte.
pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Read lowercase hex of whole bytes.
/// # Arguments
/// * `text` - The hex text.
/// # Returns
/// The bytes, or `None` for text that is not lowercase hex of whole bytes.
pub(super) fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2)
        || !text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// Escape text as Fossil `htmlize` does for the `%h` conversion.
/// # Arguments
/// * `text` - Text without NUL.
/// # Returns
/// The text with `<`, `>`, `&`, `"` and `'` replaced by their HTML entities.
fn htmlize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Give the event comment of an attachment added to a ticket, as Fossil 2.29 writes it.
///
/// `manifest_crosslink` formats `Add attachment [/artifact/%!S|%h] to ticket [%!S|%S]`.
/// `%!S` keeps the first 16 characters of a hash and `%S` the first 10, the defaults of
/// `hash-digits` in `printf.c`, and `%h` escapes HTML.
/// # Arguments
/// * `source` - The payload hash of the A card.
/// * `filename` - The filename of the A card.
/// * `target` - The K of the A card.
/// # Returns
/// The comment.
pub(super) fn attachment_comment(source: &str, filename: &str, target: &str) -> String {
    let short = |text: &str, n: usize| text.chars().take(n).collect::<String>();
    format!(
        "Add attachment [/artifact/{}|{}] to ticket [{}|{}]",
        short(source, 16),
        htmlize(filename),
        short(target, 16),
        short(target, 10)
    )
}

/// Give the carrier filename of a record (ENC-07).
/// # Arguments
/// * `kind` - The record kind.
/// * `payload` - The payload hash.
/// # Returns
/// `gossil-<kind>-<payload>.json`.
fn filename(kind: &str, payload: &str) -> String {
    format!("gossil-{kind}-{payload}.json")
}

/// Give the derived `g_compartment` row of a declaration, in column order.
/// # Arguments
/// * `record` - The record.
/// * `title` - The title of the entity, which names the compartment.
/// * `payload` - The payload hash of the record.
/// # Returns
/// The row of a `compartment` record, or `None` for a kind with no such row.
fn derived_rows(record: &Record, title: &str, payload: &str) -> Option<Vec<Value>> {
    let Record::Compartment(declaration) = record else {
        return None;
    };
    let (role, store, backend) = match (declaration.role, declaration.backend) {
        (Role::Code, Backend::Git) => ("code", "git", "git"),
        (Role::Agentic, _) => ("agentic", "native", "native"),
        (Role::Code, Backend::Native) => ("code", "native", "native"),
    };
    let format = match declaration.object_format {
        Some(ObjectFormat::Sha1) => Value::Text("sha1".into()),
        Some(ObjectFormat::Sha256) => Value::Text("sha256".into()),
        None => Value::Null,
    };
    Some(vec![
        Value::Text("combined".into()),
        Value::Text(declaration.registry.key.clone()),
        Value::Text(title.into()),
        Value::Text(role.into()),
        Value::Text(store.into()),
        Value::Text(backend.into()),
        format,
        Value::Text(declaration.registry.ticket_uuid.clone()),
        Value::Text(payload.into()),
    ])
}

/// Give the sort key of a row of text, as SQLite orders it by some of its columns.
/// # Arguments
/// * `row` - The row.
/// * `columns` - The columns of the order, in order.
/// # Returns
/// The text of each column, in order.
fn row_key(row: &[Value], columns: &[usize]) -> Vec<String> {
    columns
        .iter()
        .map(|at| {
            row.get(*at)
                .and_then(Value::as_text)
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}

/// Give the object format of each declared Git entry and the ID of each declared native
/// compartment, from their `g_compartment` rows.
/// # Arguments
/// * `rows` - The rows, in the column order of [`ALL_COMPARTMENTS`].
/// # Returns
/// The format of each Git entry by its registry ID, and the IDs of the native ones.
fn entry_facts<'a>(
    rows: impl Iterator<Item = &'a Vec<Value>>,
) -> (BTreeMap<String, ObjectFormat>, BTreeSet<String>) {
    let mut formats = BTreeMap::new();
    let mut natives = BTreeSet::new();
    // The proof built each row from a declaration, so each value is text or NULL.
    for row in rows {
        let text = |at: usize| row.get(at).and_then(Value::as_text).map(String::as_str);
        let id = text(1).unwrap_or_default().to_owned();
        let format = match text(6) {
            Some("sha256") => ObjectFormat::Sha256,
            _ => ObjectFormat::Sha1,
        };
        if text(5) == Some("git") {
            formats.insert(id, format);
        } else {
            natives.insert(id);
        }
    }
    (formats, natives)
}

/// Read payload bytes as a valid record.
/// # Arguments
/// * `bytes` - The payload bytes.
/// * `hash` - The payload hash, for the refusal.
/// # Returns
/// The record.
/// # Errors
/// Refuses an unsupported or invalid payload, with the diagnostic of the reader.
fn valid_record(bytes: &[u8], hash: &str) -> Result<Record, StorageError> {
    match read_with(bytes, &mut Allowance::default()) {
        ReadOutcome::Valid(record) => Ok(*record),
        ReadOutcome::Unsupported(why) | ReadOutcome::Invalid(why) => Err(StorageError::state(
            format!("the record payload {hash} is not a valid record of this build: {why}"),
        )),
    }
}

/// Read one text value.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// The text.
/// # Errors
/// Refuses another type with [`DIFFERS`].
pub(super) fn text(value: Option<&Value>) -> Result<String, StorageError> {
    match value {
        Some(Value::Text(text)) => Ok(text.clone()),
        _ => Err(StorageError::state(DIFFERS)),
    }
}

/// Read the text value of the first column of each row.
/// # Arguments
/// * `rows` - The rows.
/// # Returns
/// The texts, in row order.
/// # Errors
/// Refuses another type with [`DIFFERS`].
pub(super) fn texts(rows: &[Vec<Value>]) -> Result<Vec<String>, StorageError> {
    rows.iter().map(|row| text(row.first())).collect()
}

/// Read one integer value.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// The integer.
/// # Errors
/// Refuses another type with [`DIFFERS`].
fn integer(value: Option<&Value>) -> Result<i64, StorageError> {
    match value {
        Some(Value::Integer(number)) => Ok(*number),
        _ => Err(StorageError::state(DIFFERS)),
    }
}

/// Say whether text is the decimal text of a device or inode number.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// True for 1 to 20 ASCII digits.
fn decimal(value: &Value) -> bool {
    matches!(value, Value::Text(text) if (1..=20).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()))
}

/// Say whether a value is the hex of an absolute native path.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// True for lowercase hex of bytes that start with `/` and hold no NUL.
fn path_hex(value: &Value) -> bool {
    match value {
        Value::Text(text) => {
            from_hex(text).is_some_and(|bytes| bytes.first() == Some(&b'/') && !bytes.contains(&0))
        }
        _ => false,
    }
}

impl WriteTransaction<'_> {
    /// Refuse config rows of the compartments that differ from the rows of `g_compartment`
    /// (D3 of the compartment addressing amendment, as changed on 2026-12-09).
    ///
    /// Each shared compartment has exactly one row `gossil-compartment:NAME`, whose text
    /// value [`config_row`] gives, and no other row has a key of that form. A private
    /// compartment has no row. The full
    /// proof calls it with the rows that the replay gives, and a read or a write of the
    /// registry with the stored rows, which the full proof checks against the tickets.
    /// # Arguments
    /// * `compartments` - The rows of `g_compartment`, in column order.
    /// * `published` - The registry ID of each published Git entry.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when the config rows are exactly the expected rows.
    /// # Errors
    /// Refuses a row that names no compartment, a row with another value, and a missing
    /// row, each by its key, exhausted ceilings and SQL failures.
    pub(super) async fn check_compartment_config(
        &mut self,
        compartments: &[Vec<Value>],
        published: &BTreeSet<String>,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let mut expected: BTreeMap<String, String> = compartments
            .iter()
            .filter_map(|row| config_row(row, published))
            .collect();
        let held =
            bounded_rows(self, COMPARTMENT_CONFIG, vec![], usize::MAX, 1 << 16, work).await?;
        for row in &held {
            let bytes = |at: usize| blob_text(row.get(at)).unwrap_or_default();
            let key = bytes(0);
            let Some(value) = expected.remove(&key) else {
                let private = compartments.iter().any(|row| {
                    row.get(2)
                        .and_then(Value::as_text)
                        .map(|name| format!("{COMPARTMENT_KEY}{name}"))
                        == Some(key.clone())
                });
                let what = if private {
                    "names a private compartment, which has no config row, because a stock clone of the SQLite file keeps every config row"
                } else {
                    "names no compartment of the registry"
                };
                return Err(StorageError::state(format!(
                    "the config row {key} {what}. {CONFIG_RECOVERY}"
                )));
            };
            if row.get(1) != Some(&Value::Text("text".into())) || bytes(2) != value {
                return Err(StorageError::state(format!(
                    "the config row {key} does not hold {value}, the ID, privacy, role and store of its compartment. {CONFIG_RECOVERY}"
                )));
            }
        }
        if let Some(key) = expected.into_keys().next() {
            return Err(StorageError::state(format!(
                "the compartment {} has no config row {key}. {CONFIG_RECOVERY}",
                &key[COMPARTMENT_KEY.len()..]
            )));
        }
        Ok(())
    }

    /// Give the name and the path patterns of each native compartment, from the column
    /// `gossil_paths` of its ticket row.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Each name and list, in the order of the registry ID.
    /// # Errors
    /// Refuses a native compartment whose ticket row holds no valid list, exhausted
    /// ceilings and SQL failures.
    pub(super) async fn native_patterns(
        &mut self,
        work: &mut Budget,
    ) -> Result<Vec<(String, Vec<String>)>, StorageError> {
        Ok(self
            .native_claims(work)
            .await?
            .into_iter()
            .map(|(_, name, paths)| (name, paths))
            .collect())
    }

    /// Give the registry ID, the name and the path patterns of each native compartment,
    /// as [`Self::native_patterns`] does.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Each ID, name and list, in the order of the registry ID.
    /// # Errors
    /// The refusals of [`Self::native_patterns`].
    pub(super) async fn native_claims(
        &mut self,
        work: &mut Budget,
    ) -> Result<Vec<(String, String, Vec<String>)>, StorageError> {
        let rows =
            bounded_rows(self, NATIVE_PATTERNS, vec![], usize::MAX, usize::MAX, work).await?;
        rows.iter()
            .map(|row| {
                let name = text(row.first())?;
                let id = text(row.get(2))?;
                let paths = match row.get(1) {
                    Some(Value::Text(value)) => crate::compartment_paths::from_json(value),
                    _ => None,
                };
                let paths = paths.ok_or_else(|| {
                    StorageError::state(format!(
                        "the ticket row of the native compartment {name} holds no valid list of path patterns"
                    ))
                })?;
                Ok((id, name, paths))
            })
            .collect()
    }

    /// Refuse a new native compartment that claims a pattern or a tracked path of a working
    /// copy that another native compartment claims (point s of the compartment addressing
    /// amendment).
    ///
    /// Only a pair with a new compartment is checked against the tracked paths. A later
    /// `add` may track a path that two older compartments match, and that path stays on
    /// its code branch (decision 4), so it never stops a later write or `verify`.
    /// # Arguments
    /// * `fresh` - The names of the native compartments that this write adds.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when no new compartment shares a pattern or a tracked path.
    /// # Errors
    /// Refuses the first overlap, with both compartments and both patterns, and the
    /// refusals of [`Self::native_patterns`].
    pub(super) async fn refuse_overlaps(
        &mut self,
        fresh: &[String],
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        if fresh.is_empty() {
            return Ok(());
        }
        let lists = self.native_patterns(work).await?;
        let paths = self.tracked_paths(work).await?;
        for new in lists.iter().filter(|(name, _)| fresh.contains(name)) {
            for other in lists.iter().filter(|(name, _)| name != &new.0) {
                let pair = [other.clone(), new.clone()];
                let found =
                    crate::compartment_paths::find_overlap(&pair, paths.iter().map(String::as_str));
                if let Some(overlap) = found.map_err(StorageError::state)? {
                    return Err(StorageError::state(overlap.to_string()));
                }
            }
        }
        self.refuse_foreign_claims(work).await
    }

    /// Refuse a working file of a compartment, tracked or saved for an undo, that the
    /// patterns of another compartment claim.
    ///
    /// A working file of a compartment stays with its compartment, by the one claim rule
    /// of add, commit and the proof, which also claims a path through its folders.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when no other compartment claims such a working file.
    /// # Errors
    /// Refuses the first such working file, and the refusals of
    /// [`Self::native_patterns`].
    pub(super) async fn refuse_foreign_claims(
        &mut self,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let natives = self.native_claims(work).await?;
        let claims =
            crate::compartment_paths::Claims::with_ids(&natives).map_err(StorageError::state)?;
        let owned = bounded_rows(self, "SELECT DISTINCT pathname,compartment FROM g_vfile WHERE compartment IS NOT NULL UNION SELECT pathname,compartment FROM g_undo_vfile WHERE compartment IS NOT NULL ORDER BY 1", vec![], usize::MAX, 1 << 16, work).await?;
        for row in &owned {
            let path = text(row.first())?;
            let id = text(row.get(1))?;
            let claim = claims.named(&path, false).map_err(StorageError::state)?;
            if let Some(claim) = claim.filter(|claim| claim.id != Some(id.as_str())) {
                return Err(StorageError::state(format!(
                    "the compartment {} would claim {path:?} with the pattern {:?}, which a working copy tracks for another compartment; give it a pattern that does not match that path",
                    claim.compartment.unwrap_or("agent"),
                    claim.pattern
                )));
            }
        }
        Ok(())
    }

    /// Refuse two native compartments that hold one pattern, for the full proof.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when each pattern belongs to at most one compartment.
    /// # Errors
    /// Refuses the first pattern that two compartments hold, and the refusals of
    /// [`Self::native_patterns`].
    pub(super) async fn refuse_equal_patterns(
        &mut self,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let lists = self.native_patterns(work).await?;
        let found = crate::compartment_paths::find_overlap(&lists, std::iter::empty());
        match found.map_err(StorageError::state)? {
            None => Ok(()),
            Some(overlap) => Err(StorageError::state(overlap.to_string())),
        }
    }

    /// Give every tracked path of every working copy, once each, in byte order.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The paths.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn tracked_paths(
        &mut self,
        work: &mut Budget,
    ) -> Result<Vec<String>, StorageError> {
        let rows = bounded_rows(self, "SELECT DISTINCT CAST(pathname AS BLOB) FROM g_vfile WHERE pathname IS NOT NULL ORDER BY 1", vec![], usize::MAX, 1 << 16, work).await?;
        Ok(rows
            .iter()
            .filter_map(|row| blob_text(row.first()))
            .collect())
    }

    /// Admit every attachment as the carrier of one valid record, with each row it gives.
    ///
    /// The attachments are read in pages of 256, in RID order. Each must be a private
    /// blob whose raw bytes are a Fossil attachment and a carrier of ENC-08. Its payload
    /// must be a private blob that reads as a valid record of this build, and the pair
    /// must pass [`check_carrier_for`]. The target K must be an admitted artifact entity
    /// whose creation comes before the carrier in RID order. A `compartment` record must
    /// name the entity and the host, and its payload must be the one that the entity's
    /// `gossil_declaration` names. Two entries may not share an anchor commit. A
    /// `logical_change` record follows [`check_change`], once on each K, and a
    /// `planned_for` link follows [`check_link`] and names the declaration of its K, which
    /// comes before it. No two links share a relation ID.
    ///
    /// The `attachment`, `event` and `g_change_record` rows of each carrier must equal
    /// what its replay gives, and the counts of `attachment` and `g_change_record` must be
    /// the count of the carriers. Each declared entry must have a declaration carrier. The
    /// tables `g_change` and `g_change_issue` must hold exactly the rows of the replay.
    /// # Arguments
    /// * `principal` - The authenticated owner, who may read private content.
    /// * `limits` - The admission ceilings. The parser input ceiling bounds each row.
    /// * `entities` - The admitted artifact entities, by their K.
    /// * `tasks` - The Gest ID and the artifacts of each admitted task, by its K.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The facts of each carrier, the expected `g_compartment` row of each entry, and the
    /// key, K and source of each change.
    /// # Errors
    /// Refuses a public attachment through `attachment_privacy_refusal` of `source_publish.rs`,
    /// each broken rule above by name, a row that differs from replay with [`DIFFERS`] or
    /// [`CHANGES_DIFFER`], exhausted ceilings and SQL failures.
    pub(super) async fn admit_records(
        &mut self,
        principal: &Principal,
        limits: AdmissionLimits,
        entities: &BTreeMap<String, ArtifactEntity>,
        tasks: &BTreeMap<String, TaskFacts>,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<AdmittedRecords, StorageError> {
        let width = limits.parser.input_bytes;
        let row_bytes = width.saturating_mul(2).saturating_add(512);
        // The proof checked the principal against `g_storage` before it admits records.
        let host = principal.repository.clone();
        let total = bounded_scalar(self, "SELECT count(*) FROM attachment", vec![], work).await?;
        if usize::try_from(total).map_or(true, |total| total > limits.parser.entries) {
            return Err(StorageError::state("recording SQL count limit"));
        }
        let mut facts = Vec::new();
        let mut compartments: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut anchors: BTreeMap<String, String> = BTreeMap::new();
        // The declaration of each change by K, with its key and source, and the rows of
        // `g_change_issue` by payload hash.
        let mut changes: BTreeMap<String, (String, RecordRef, Source)> = BTreeMap::new();
        let mut links: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        let mut relations = BTreeSet::new();
        // The versions and the linked tasks of each change by K, and the expected rows of
        // `g_change_commit` and `g_change_point`.
        let mut versions: BTreeMap<String, Vec<RecordRef>> = BTreeMap::new();
        let mut linked: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut commits: Vec<Vec<Value>> = Vec::new();
        let mut points: Vec<Vec<Value>> = Vec::new();
        // The points of each relation ID, and the expected rows of `g_change_supersedes`.
        let mut families: BTreeMap<String, PointFamily> = BTreeMap::new();
        let mut supersedes: Vec<Vec<Value>> = Vec::new();
        // The finished versions of the done mark of each change by K, the tasks of its
        // `implements` links, and the expected rows of `g_change_done`.
        let mut dones: BTreeMap<String, Vec<RecordRef>> = BTreeMap::new();
        let mut implemented: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut done_rows: Vec<Vec<Value>> = Vec::new();
        // The registry ID and the artifacts of each published Git entry.
        let mut published = BTreeSet::new();
        let mut published_rids: Vec<i64> = entities
            .values()
            .filter(|entity| entity.public)
            .map(|entity| entity.rid)
            .collect();
        let mut after = i64::MIN;
        loop {
            work.charge_decoded(256 * 512 + 512)?;
            let page = self.query_bound("SELECT a.attachid,b.uuid,b.rcvid,EXISTS(SELECT 1 FROM private p WHERE p.rid=a.attachid),a.isLatest,a.mtime,a.src,a.target,a.filename,a.comment,a.user,(SELECT max(o.mtime) FROM attachment o WHERE o.target=a.target AND o.filename=a.filename) FROM attachment a LEFT JOIN blob b ON b.rid=a.attachid WHERE a.attachid>?1 ORDER BY a.attachid LIMIT 256", vec![Value::Integer(after)]).await?;
            validate_retained_rows(&page, page.len(), row_bytes)?;
            charge_retained_text(&page, work)?;
            if page.is_empty() {
                break;
            }
            for row in &page {
                let rid = integer(row.first())?;
                after = rid;
                let hash = text(row.get(1))?;
                let fact = self
                    .admit_carrier(principal, &hash, &host, entities, work, parse)
                    .await?;
                let (record, carrier, julian) = fact.replay;
                let kind = record.kind().as_str();
                let name = filename(kind, &carrier.payload_hash);
                let entity = &entities[&carrier.target];
                // `isLatest` is 1 for the carrier whose date is the latest of its target
                // and filename, as Fossil sets it after each insert.
                let latest = i64::from(row.get(5) == row.get(11));
                // The carrier has the privacy of its ticket, which is public only for a
                // published Git entry. The rule of a published entry, which the proof runs
                // first, refuses each other public attachment by name.
                let expected = [
                    Value::Integer(i64::from(!entity.public)),
                    Value::Integer(latest),
                    Value::Text(carrier.payload_hash.clone()),
                    Value::Text(carrier.target.clone()),
                    Value::Text(name.clone()),
                    Value::Text(String::new()),
                    Value::Text(carrier.user.clone()),
                ];
                let held =
                    [3, 4, 6, 7, 8, 9, 10].map(|at| row.get(at).cloned().unwrap_or(Value::Null));
                let same_date = row.get(5).is_some_and(|date| near_date(date, julian));
                // The carrier is the blob of the attachment, found by its unique hash.
                if fact.rid != rid || held != expected || !same_date {
                    return Err(StorageError::state(DIFFERS));
                }
                let event = bounded_rows(self, "SELECT type,mtime,objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief,omtime FROM event WHERE objid=?1", vec![Value::Integer(rid)], 2, row_bytes, work).await?;
                let comment = attachment_comment(&carrier.payload_hash, &name, &carrier.target);
                let expected_event = [
                    Value::Text("t".into()),
                    Value::Integer(rid),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Text(carrier.user.clone()),
                    Value::Null,
                    Value::Text(comment),
                    Value::Null,
                    Value::Null,
                ];
                let same_event = match event.as_slice() {
                    [event] => {
                        event.len() == 12
                            && near_date(&event[1], julian)
                            && event[0] == expected_event[0]
                            && event[2..] == expected_event[1..]
                    }
                    _ => false,
                };
                if !same_event {
                    return Err(StorageError::state("recording native projection differs"));
                }
                let stored = bounded_rows(
                    self,
                    RECORD_ROW,
                    vec![
                        Value::Text(carrier.payload_hash.clone()),
                        Value::Text(kind.into()),
                        Value::Text(carrier.target.clone()),
                        Value::Text(hash.clone()),
                    ],
                    2,
                    row_bytes,
                    work,
                )
                .await?;
                let expected_record = vec![
                    Value::Text("combined".into()),
                    Value::Text(carrier.payload_hash.clone()),
                    Value::Text(kind.into()),
                    Value::Text(carrier.target.clone()),
                    Value::Text(hash.clone()),
                    Value::Text(entity.gest_id.clone()),
                    Value::Text("valid".into()),
                    Value::Null,
                ];
                if stored != [expected_record] {
                    return Err(StorageError::state(DIFFERS));
                }
                let ticket = TicketFacts {
                    key: &entity.gest_id,
                    ticket: &carrier.target,
                    host: &host,
                    artifacts: &entity.artifacts,
                    before: Some(rid),
                };
                // `prove_ticket` admits on a public entity only the carrier of its declaration.
                if entity.public {
                    published.insert(entity.gest_id.clone());
                    published_rids.extend([rid, fact.payload_rid]);
                }
                // `admit_carrier` refuses every other kind.
                if let Record::Compartment(declaration) = record {
                    for anchor in &declaration.anchor_commits {
                        let owner = anchors
                            .entry(anchor.clone())
                            .or_insert_with(|| entity.gest_id.clone());
                        if *owner != entity.gest_id {
                            return Err(StorageError::state(format!(
                                "the registry entries {owner} and {} share the anchor commit {anchor}",
                                entity.gest_id
                            )));
                        }
                    }
                    // A declaration always gives its row.
                    let derived = derived_rows(
                        &Record::Compartment(declaration),
                        &entity.title,
                        &carrier.payload_hash,
                    );
                    compartments.insert(carrier.target.clone(), derived.unwrap_or_default());
                } else if let Record::LogicalChange(change) = record {
                    // The source of a change is checked below, once every entry is
                    // admitted, so no registered entry counts yet.
                    let registry = entity.declaration.is_some() || entity.paths.is_some();
                    let pending = BTreeSet::new();
                    let any = match &change.source_repository {
                        Some(Source {
                            backend: Backend::Git,
                            repository_id,
                        }) => BTreeSet::from([repository_id.clone()]),
                        _ => pending,
                    };
                    let source = check_change(&change, &ticket, registry, &any)?;
                    let declaration = RecordRef {
                        carrier: hash.clone(),
                        payload: carrier.payload_hash.clone(),
                    };
                    if changes
                        .insert(
                            carrier.target.clone(),
                            (entity.gest_id.clone(), declaration, source),
                        )
                        .is_some()
                    {
                        return Err(StorageError::state(format!(
                            "the change {} has two declarations, and this build admits one",
                            entity.gest_id
                        )));
                    }
                } else if let Record::PlannedFor(link) = record {
                    let task = tasks
                        .get(&link.issue.ticket_uuid)
                        .map(|task| (task.key.as_str(), task.artifacts.as_slice()));
                    let declaration = changes
                        .get(&carrier.target)
                        .map(|(_, declaration, _)| declaration);
                    check_link(&link, &ticket, declaration, task)?;
                    if !relations.insert(link.relation_id.clone()) {
                        return Err(StorageError::state(format!(
                            "two planned_for links share the relation ID {}",
                            link.relation_id
                        )));
                    }
                    linked
                        .entry(carrier.target.clone())
                        .or_default()
                        .insert(link.issue.key.clone());
                    links.insert(
                        carrier.payload_hash.clone(),
                        issue_row(
                            &carrier.payload_hash,
                            &entity.gest_id,
                            &link.relation_id,
                            "planned_for",
                            &link.issue,
                        ),
                    );
                } else if let Record::ChangeVersion(version) = record {
                    let (formats, _) = entry_facts(compartments.values());
                    let source = changes.get(&carrier.target).map(|(_, _, source)| source);
                    let native = self.native_commit(&version, width, work).await?;
                    check_version(&version, &ticket, source, &formats, native.as_ref())?;
                    commits.push(commit_row(&version, &carrier.payload_hash, &entity.gest_id));
                    versions
                        .entry(carrier.target.clone())
                        .or_default()
                        .push(RecordRef {
                            carrier: hash.clone(),
                            payload: carrier.payload_hash.clone(),
                        });
                } else if let Record::ChangePoint(point) = record {
                    let (_, natives) = entry_facts(compartments.values());
                    let checkins = self.member_checkins(&point, width, work).await?;
                    check_point(
                        &point,
                        &ticket,
                        &PointFacts {
                            declared: changes.contains_key(&carrier.target),
                            versions: versions.get(&carrier.target).map_or(&[], Vec::as_slice),
                            natives: &natives,
                            checkins: &checkins,
                            tasks,
                        },
                    )?;
                    check_successor(
                        &point,
                        &carrier.target,
                        &entity.gest_id,
                        families.get(&point.relation_id),
                    )?;
                    let reference = RecordRef {
                        carrier: hash.clone(),
                        payload: carrier.payload_hash.clone(),
                    };
                    if let Some(family) = families.get_mut(&point.relation_id) {
                        // A withdrawal replaces each head of its relation ID.
                        family.heads = vec![(reference, point.active)];
                        for head in &point.supersedes {
                            supersedes.push(vec![
                                Value::Text("combined".into()),
                                Value::Text(carrier.payload_hash.clone()),
                                Value::Text(head.payload.clone()),
                            ]);
                        }
                    } else {
                        unique_relation(&mut relations, &point.relation_id)?;
                        families.insert(
                            point.relation_id.clone(),
                            PointFamily {
                                change: carrier.target.clone(),
                                members: point.members.clone(),
                                heads: vec![(reference, point.active)],
                            },
                        );
                    }
                    points.extend(point_rows(&point, &carrier.payload_hash, &entity.gest_id));
                } else if let Record::ChangeDone(done) = record {
                    check_done(
                        &done,
                        &ticket,
                        changes.contains_key(&carrier.target),
                        versions.get(&carrier.target).map_or(&[], Vec::as_slice),
                        dones.contains_key(&carrier.target),
                    )?;
                    done_rows.push(done_row(&done, &carrier.payload_hash, &entity.gest_id));
                    dones.insert(carrier.target.clone(), done.versions);
                } else if let Record::Implements(link) = record {
                    let task = tasks
                        .get(&link.issue.ticket_uuid)
                        .map(|task| (task.key.as_str(), task.artifacts.as_slice()));
                    let none = BTreeSet::new();
                    let done_of = implemented.entry(carrier.target.clone()).or_default();
                    check_implements(
                        &link,
                        &ticket,
                        &ImplementsFacts {
                            done: dones.get(&carrier.target).map(Vec::as_slice),
                            task,
                            linked: linked.get(&carrier.target).unwrap_or(&none),
                            implemented: done_of,
                        },
                    )?;
                    done_of.insert(link.issue.key.clone());
                    unique_relation(&mut relations, &link.relation_id)?;
                    links.insert(
                        carrier.payload_hash.clone(),
                        issue_row(
                            &carrier.payload_hash,
                            &entity.gest_id,
                            &link.relation_id,
                            "implements",
                            &link.issue,
                        ),
                    );
                }
                facts.push(RecordFact {
                    carrier_rid: rid,
                    carrier_hash: hash,
                    receipt: fact.receipt,
                    payload_rid: fact.payload_rid,
                    payload_hash: carrier.payload_hash,
                    payload_receipt: fact.payload_receipt,
                });
            }
        }
        if facts.len() as i64 != total {
            return Err(StorageError::state(DIFFERS));
        }
        let records = bounded_scalar(
            self,
            "SELECT count(*) FROM g_change_record NOT INDEXED",
            vec![],
            work,
        )
        .await?;
        if records != total {
            return Err(StorageError::state(DIFFERS));
        }
        for (k, entity) in entities {
            if entity.declaration.is_some() && !compartments.contains_key(k) {
                return Err(StorageError::state(format!(
                    "the registry entry {} names a declaration that no carrier on its ticket {k} holds",
                    entity.gest_id
                )));
            }
        }
        // A done mark with a version has an `implements` link to each task of its change,
        // and a done mark with none has no link (COMP-04, COMP-T21).
        let none = BTreeSet::new();
        for (k, finished) in &dones {
            let key = changes
                .get(k)
                .map_or(k.as_str(), |(key, _, _)| key.as_str());
            check_complete(
                key,
                finished,
                linked.get(k).unwrap_or(&none),
                implemented.get(k).unwrap_or(&none),
            )?;
        }
        // The Git source of each change is a declared Git entry.
        for (key, _, source) in changes.values() {
            let declared = compartments.values().any(|row| {
                row.get(1).and_then(Value::as_text) == Some(&source.repository_id)
                    && row.get(5) == Some(&Value::Text("git".into()))
            });
            if source.backend == Backend::Git && !declared {
                return Err(StorageError::state(format!(
                    "the logical change {key} names the Git source {}, which no registry entry declares",
                    source.repository_id
                )));
            }
        }
        let mut expected: Vec<Vec<Value>> = changes
            .iter()
            .map(|(k, (key, declaration, _))| {
                vec![
                    Value::Text("combined".into()),
                    Value::Text(key.clone()),
                    Value::Text(k.clone()),
                    Value::Text(declaration_heads(&declaration.payload)),
                ]
            })
            .collect();
        expected.sort_by(|a, b| a[1].as_text().cmp(&b[1].as_text()));
        let held = bounded_rows(
            self,
            ALL_CHANGES,
            vec![],
            expected.len().saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        if held != expected {
            return Err(StorageError::state(CHANGES_DIFFER));
        }
        let expected: Vec<Vec<Value>> = links.into_values().collect();
        let held = bounded_rows(
            self,
            ALL_CHANGE_ISSUES,
            vec![],
            expected.len().saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        if held != expected {
            return Err(StorageError::state(CHANGES_DIFFER));
        }
        let tables = [
            (commits, ALL_CHANGE_COMMITS, &[0, 1, 2, 3, 4, 5][..]),
            (points, ALL_CHANGE_POINTS, &[0, 1, 5, 8][..]),
            (done_rows, ALL_CHANGE_DONES, &[0, 1][..]),
            (supersedes, ALL_CHANGE_SUPERSEDES, &[0, 1, 2][..]),
        ];
        for (mut expected, sql, columns) in tables {
            expected.sort_by_key(|row| row_key(row, columns));
            let held = bounded_rows(
                self,
                sql,
                vec![],
                expected.len().saturating_add(1),
                row_bytes,
                work,
            )
            .await?;
            if held != expected {
                return Err(StorageError::state(CHANGES_DIFFER));
            }
        }
        let mut compartments: Vec<Vec<Value>> = compartments.into_values().collect();
        compartments.sort_by(|a, b| a[1].as_text().cmp(&b[1].as_text()));
        published_rids.sort_unstable();
        published_rids.dedup();
        Ok(AdmittedRecords {
            published,
            published_rids,
            facts,
            compartments,
            changes: changes
                .into_iter()
                .map(|(k, (key, _, source))| (key, (k, source)))
                .collect(),
        })
    }

    /// Replay one carrier and its payload, and check every rule that needs no row.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `hash` - The native name of the attachment.
    /// * `host` - The repository ID of the host.
    /// * `entities` - The admitted artifact entities, by their K.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The facts of the carrier and the record, carrier and date that its replay gives.
    /// # Errors
    /// Refuses each broken rule by name, exhausted ceilings and SQL failures.
    async fn admit_carrier(
        &mut self,
        principal: &Principal,
        hash: &str,
        host: &str,
        entities: &BTreeMap<String, ArtifactEntity>,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<CarrierReplay, StorageError> {
        let (rid, receipt, bytes) = self.recorded_content(principal, hash, work).await?;
        let parsed = parse_recording_budgeted(self, &bytes, parse, work).await?;
        let julian = parsed.date().unwrap_or_default();
        // A carrier that `parse_carrier` reads has exactly the A, D, U and Z cards, so it
        // is an attachment.
        let carrier = match parse_carrier(&bytes) {
            Ok(carrier) if parsed.artifact_type() == ArtifactType::Attachment => carrier,
            other => {
                let why = other.map_or_else(|not| not.0, |_| "it is no attachment".to_owned());
                return Err(StorageError::state(format!(
                    "the attachment {hash} is not the carrier of a Gossil record: {why}"
                )));
            }
        };
        drop(bytes);
        // The guard of the tables that stay empty, and the proof of the issues, which run
        // first, leave only attachments on the tickets of admitted artifact entities.
        let Some(entity) = entities
            .get(&carrier.target)
            .filter(|entity| entity.rid < rid)
        else {
            return Err(StorageError::state(format!(
                "the record carrier {hash} comes before the ticket {} that it targets, or that ticket is no artifact entity of this repository",
                carrier.target
            )));
        };
        let payload = bounded_rows(
            self,
            BLOB_ROW,
            vec![Value::Text(carrier.payload_hash.clone())],
            2,
            256,
            work,
        )
        .await?;
        let [_] = payload.as_slice() else {
            return Err(StorageError::state(format!(
                "the record carrier {hash} names the payload {}, which the repository does not hold",
                carrier.payload_hash
            )));
        };
        // A payload has the privacy of its ticket. `attachment_privacy_refusal`, which runs
        // before the proof, and `expect_shared_tables`, after it, refuse each other privacy.
        let (payload_rid, payload_receipt, bytes) = self
            .recorded_content(principal, &carrier.payload_hash, work)
            .await?;
        let record = valid_record(&bytes, &carrier.payload_hash)?;
        drop(bytes);
        check_carrier_for(&record, &carrier).map_err(|not| {
            StorageError::state(format!(
                "the attachment {hash} is not the carrier of a Gossil record: {}",
                not.0
            ))
        })?;
        match &record {
            Record::Compartment(declaration) => {
                if declaration.registry.key != entity.gest_id
                    || declaration.registry.repository_id != host
                {
                    return Err(StorageError::state(format!(
                        "the declaration {} names another entity or repository than its ticket {}",
                        carrier.payload_hash, carrier.target
                    )));
                }
                if entity.declaration.as_deref() != Some(carrier.payload_hash.as_str()) {
                    return Err(StorageError::state(format!(
                        "the compartment record {} on the ticket {} is not the declaration that the entity {} names",
                        carrier.payload_hash, carrier.target, entity.gest_id
                    )));
                }
                check_paths_for(declaration, entity.paths.as_deref(), &entity.gest_id)?;
            }
            Record::LogicalChange(_)
            | Record::PlannedFor(_)
            | Record::ChangeVersion(_)
            | Record::ChangePoint(_)
            | Record::Implements(_)
            | Record::ChangeDone(_) => {}
        }
        Ok(CarrierReplay {
            rid,
            receipt,
            payload_rid,
            payload_receipt,
            replay: (record, carrier, julian),
        })
    }

    /// Admit the local rows of the source registry against the declared entries.
    ///
    /// Each `g_source_location` row belongs to the owner, has a location ID of 32
    /// letters from `[k-z]`, and names a declared Git entry. It holds the hex of an
    /// absolute path as its root and common directory, and the decimal text of a device
    /// and an inode. The locations of one entry share one common directory (SRC-09). Each
    /// `g_git_checkout` row belongs to the owner, names a declared Git entry, and holds
    /// the root of one location of that entry (SRC-10). The tables are small, so the
    /// proof reads them whole.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `git` - The registry ID of each declared entry with the backend `git`.
    /// * `row_bytes` - The ceiling of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when every row holds.
    /// # Errors
    /// Refuses the first row that breaks a rule, exhausted ceilings and SQL failures.
    pub(super) async fn admit_locations(
        &mut self,
        principal: &Principal,
        git: &BTreeSet<String>,
        row_bytes: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let known = |value: &Value| matches!(value, Value::Text(id) if git.contains(id));
        // Each value that `key` reads passed `known` or `path_hex` first, so it is text.
        let key = |value: &Value| value.as_text().cloned().unwrap_or_default();
        let owner = Value::Text(principal.owner.clone());
        let count =
            bounded_scalar(self, "SELECT count(*) FROM g_source_location", vec![], work).await?;
        let rows = bounded_rows(
            self,
            "SELECT owner_id,location_id,registry_id,root_path_hex,common_dir_hex,device,inode FROM g_source_location ORDER BY owner_id,location_id",
            vec![],
            usize::try_from(count).unwrap_or(0).saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        let mut common: BTreeMap<String, String> = BTreeMap::new();
        let mut roots: BTreeSet<(String, String)> = BTreeSet::new();
        for row in &rows {
            let valid = row.len() == 7
                && row[0] == owner
                && matches!(&row[1], Value::Text(id) if crate::change_record::is_letters(id))
                && known(&row[2])
                && path_hex(&row[3])
                && path_hex(&row[4])
                && decimal(&row[5])
                && decimal(&row[6])
                && *common.entry(key(&row[2])).or_insert_with(|| key(&row[4])) == key(&row[4]);
            if !valid {
                return Err(StorageError::state(
                    "a row of g_source_location names no location of a declared Git entry of this owner",
                ));
            }
            roots.insert((key(&row[2]), key(&row[3])));
        }
        let count =
            bounded_scalar(self, "SELECT count(*) FROM g_git_checkout", vec![], work).await?;
        let rows = bounded_rows(
            self,
            "SELECT owner_id,git_registry_id,path FROM g_git_checkout ORDER BY owner_id,git_registry_id",
            vec![],
            usize::try_from(count).unwrap_or(0).saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        for row in &rows {
            let root = match row.get(2) {
                Some(Value::Text(path)) => to_hex(path.as_bytes()),
                _ => String::new(),
            };
            let valid = row.len() == 3
                && row[0] == owner
                && known(&row[1])
                && roots.contains(&(key(&row[1]), root));
            if !valid {
                return Err(StorageError::state(
                    "a row of g_git_checkout names no location of a declared Git entry of this owner",
                ));
            }
        }
        Ok(())
    }

    /// Admit the local rows of the source registry against the Git entries that the
    /// declarations name, as [`Self::admit_locations`] does in the full proof. Each write of
    /// a location row runs it before it commits.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `row_bytes` - The ceiling of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when every row holds.
    /// # Errors
    /// Gives the refusals of the declarations and of [`Self::admit_locations`].
    pub(super) async fn admit_git_locations(
        &mut self,
        principal: &Principal,
        row_bytes: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let mut git = BTreeSet::new();
        for (row, _) in self.declared_entries(principal, work).await? {
            if row.get(2) == Some(&Value::Text("git".into())) {
                git.insert(text(row.first())?);
            }
        }
        self.admit_locations(principal, &git, row_bytes, work).await
    }

    /// Read the facts of each check-in that a `checkin` member of a point names.
    /// # Arguments
    /// * `point` - The point.
    /// * `width` - The ceiling of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The facts by hash, or `None` for a hash that names no check-in.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn member_checkins(
        &mut self,
        point: &ChangePoint,
        width: usize,
        work: &mut Budget,
    ) -> Result<BTreeMap<String, Option<CheckinFacts>>, StorageError> {
        let mut found = BTreeMap::new();
        for member in &point.members {
            let Member::Checkin { checkin, .. } = member else {
                continue;
            };
            let rows = bounded_rows(
                self,
                CHECKIN_ROW,
                vec![Value::Text(checkin.clone())],
                1,
                256,
                work,
            )
            .await?;
            let facts = match rows.first() {
                Some(row) => {
                    let rid = integer(row.first())?;
                    Some(CheckinFacts {
                        rid,
                        private: row.get(1) == Some(&Value::Integer(1)),
                        branch: self.checkin_branch(rid, width, work).await?,
                    })
                }
                None => None,
            };
            found.insert(checkin.clone(), facts);
        }
        Ok(found)
    }

    /// Read the facts of the check-in that a native version names.
    /// # Arguments
    /// * `version` - The version.
    /// * `width` - The ceiling of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The facts, or `None` for a version of a Git source and for a hash that names no
    /// check-in.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn native_commit(
        &mut self,
        version: &ChangeVersion,
        width: usize,
        work: &mut Budget,
    ) -> Result<Option<NativeCommit>, StorageError> {
        if version.commit.source_repository.backend != Backend::Native {
            return Ok(None);
        }
        let rows = bounded_rows(
            self,
            CHECKIN_ROW,
            vec![Value::Text(version.commit.oid.clone())],
            1,
            256,
            work,
        )
        .await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let rid = integer(row.first())?;
        let parents = bounded_rows(
            self,
            PARENTS_OF,
            vec![Value::Integer(rid)],
            usize::MAX,
            256,
            work,
        )
        .await?;
        Ok(Some(NativeCommit {
            rid,
            branch: self.checkin_branch(rid, width, work).await?,
            parents: texts(&parents)?,
        }))
    }

    /// Read the stored points of one relation ID, for the rules of a withdrawal.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `relation` - The relation ID.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The change, the members and the heads of the relation ID, or `None` when no point
    /// has it.
    /// # Errors
    /// Refuses a head that is no valid point with [`DIFFERS`], exhausted ceilings and SQL
    /// failures.
    pub(super) async fn point_family(
        &mut self,
        principal: &Principal,
        relation: &str,
        work: &mut Budget,
    ) -> Result<Option<PointFamily>, StorageError> {
        let rows = bounded_rows(
            self,
            POINT_HEADS,
            vec![Value::Text(relation.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        let Some(first) = rows.first() else {
            return Ok(None);
        };
        let payload = text(first.first())?;
        let point = valid_point(self, principal, &payload, work).await?;
        let mut heads = Vec::new();
        for row in &rows {
            heads.push((
                RecordRef {
                    carrier: text(row.get(2))?,
                    payload: text(row.first())?,
                },
                row.get(1) == Some(&Value::Integer(1)),
            ));
        }
        Ok(Some(PointFamily {
            change: text(first.get(3))?,
            members: point.members,
            heads,
        }))
    }

    /// Read the change of a stored K, with its source.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `k` - The K.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The key and the source of the change, or `None` when no change has the K.
    /// # Errors
    /// Refuses a declaration that is no logical change of the change, exhausted ceilings and
    /// SQL failures.
    pub(super) async fn stored_change(
        &mut self,
        principal: &Principal,
        k: &str,
        work: &mut Budget,
    ) -> Result<Option<(String, Source)>, StorageError> {
        let rows = bounded_rows(
            self,
            CHANGE_OF_TICKET,
            vec![Value::Text(k.into())],
            1,
            1024,
            work,
        )
        .await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let key = text(row.first())?;
        let heads: Vec<String> = serde_json::from_str(&text(row.get(1))?)
            .map_err(|error| StorageError::caused("declaration heads of a change", error))?;
        let source = match heads.as_slice() {
            [payload] => {
                let (_, _, bytes) = self.recorded_content(principal, payload, work).await?;
                match valid_record(&bytes, payload)? {
                    Record::LogicalChange(change) if change.change_id.key == key => {
                        change.source_repository
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let source = source.ok_or_else(|| {
            StorageError::state(format!(
                "the change {key} has no one declaration with a source"
            ))
        })?;
        Ok(Some((key, source)))
    }

    /// Read the reference of each valid version stored on a K, in the order of its carrier
    /// hash.
    /// # Arguments
    /// * `k` - The K of the change.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The references.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn stored_versions(
        &mut self,
        k: &str,
        work: &mut Budget,
    ) -> Result<Vec<RecordRef>, StorageError> {
        let rows = bounded_rows(
            self,
            STORED_VERSIONS,
            vec![Value::Text(k.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        rows.iter()
            .map(|row| {
                Ok(RecordRef {
                    carrier: text(row.first())?,
                    payload: text(row.get(1))?,
                })
            })
            .collect()
    }

    /// Refuse a relation ID that a stored link or point, or another record of the write, has.
    /// # Arguments
    /// * `relations` - The relation ID of each record of the write so far.
    /// * `id` - The relation ID of the next record.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when no other record has the ID, after the ID joins the set.
    /// # Errors
    /// Refuses an ID that another record has, exhausted ceilings and SQL failures.
    async fn fresh_relation(
        &mut self,
        relations: &mut BTreeSet<String>,
        id: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let held = bounded_scalar(
            self,
            "SELECT (SELECT count(*) FROM g_change_issue WHERE relation_id=?1)+(SELECT count(*) FROM g_change_point WHERE relation_id=?1)",
            vec![Value::Text(id.into())],
            work,
        )
        .await?;
        if held != 0 || !relations.insert(id.to_owned()) {
            return Err(StorageError::state(format!(
                "the relation ID {id} names another record"
            )));
        }
        Ok(())
    }

    /// Read the done mark stored on a K.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `k` - The K of the change.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// The done mark, or `None` when the change has none.
    /// # Errors
    /// Refuses a payload that is no valid done mark with [`DIFFERS`], exhausted ceilings
    /// and SQL failures.
    pub(super) async fn stored_done(
        &mut self,
        principal: &Principal,
        k: &str,
        work: &mut Budget,
    ) -> Result<Option<ChangeDone>, StorageError> {
        let rows =
            bounded_rows(self, STORED_DONE, vec![Value::Text(k.into())], 1, 256, work).await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let payload = text(row.first())?;
        let (_, _, bytes) = self.recorded_content(principal, &payload, work).await?;
        let record = valid_record(&bytes, &payload)?;
        record
            .into_done()
            .ok_or(StorageError::state(DIFFERS))
            .map(Some)
    }

    /// Give the D card of the newest artifact of a stored K: its newest ticket artifact or
    /// its newest record carrier (ENC-07).
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `k` - The K.
    /// * `limits` - The admission ceilings.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The date.
    /// # Errors
    /// Gives the refusals of the proof of the ticket, refuses a carrier that does not
    /// parse, and refuses exhausted ceilings and SQL failures.
    pub(super) async fn newest_on(
        &mut self,
        principal: &Principal,
        k: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<NativeDate, StorageError> {
        let (creation, _) = self.prove_ticket(principal, k, limits, work, parse).await?;
        let mut newest = creation.latest_date();
        let rows = bounded_rows(
            self,
            NEWEST_CARRIERS,
            vec![Value::Text(k.into())],
            usize::MAX,
            256,
            work,
        )
        .await?;
        for name in texts(&rows)? {
            let (_, _, bytes) = self.recorded_content(principal, &name, work).await?;
            let carrier = parse_carrier(&bytes).map_err(|not| {
                StorageError::state(format!(
                    "the attachment {name} is not the carrier of a Gossil record: {}",
                    not.0
                ))
            })?;
            newest = newest.max(carrier.date);
        }
        Ok(newest)
    }

    /// Give the anchor commits of every declared Git entry, with the entry that holds each.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Each entry with its declaration, in the order of its registry ID.
    /// # Errors
    /// Refuses a declaration that is not a valid record, a record of another kind with
    /// [`DIFFERS`], exhausted ceilings and SQL failures.
    async fn declared_entries(
        &mut self,
        principal: &Principal,
        work: &mut Budget,
    ) -> Result<Vec<(Vec<Value>, CompartmentDeclaration)>, StorageError> {
        let count = bounded_scalar(
            self,
            "SELECT count(*) FROM g_compartment WHERE declaration_payload IS NOT NULL",
            vec![],
            work,
        )
        .await?;
        let rows = bounded_rows(
            self,
            "SELECT compartment_id,name,backend,object_format,registry_ticket,declaration_payload FROM g_compartment WHERE scope_key='combined' AND declaration_payload IS NOT NULL ORDER BY compartment_id",
            vec![],
            usize::try_from(count).unwrap_or(0).saturating_add(1),
            1 << 20,
            work,
        )
        .await?;
        let mut entries = Vec::new();
        for row in rows {
            let payload = text(row.get(5))?;
            let (_, _, bytes) = self.recorded_content(principal, &payload, work).await?;
            let Record::Compartment(declaration) = valid_record(&bytes, &payload)? else {
                return Err(StorageError::state(DIFFERS));
            };
            entries.push((row, declaration));
        }
        Ok(entries)
    }
}

/// The Gest ID, the project and the artifacts of one task.
pub(super) struct TaskFacts {
    /// The Gest ID of the task.
    pub(super) key: String,
    /// The Gest ID of the project of the task.
    pub(super) project: String,
    /// The RID and the native name of each artifact of the ticket, the creation first.
    pub(super) artifacts: Vec<(i64, String)>,
}

/// The replay of one carrier, which holds its facts, and the record, carrier and Julian date.
struct CarrierReplay {
    /// The RID of the carrier.
    rid: i64,
    /// The receipt of the carrier.
    receipt: i64,
    /// The RID of the payload.
    payload_rid: i64,
    /// The receipt of the payload.
    payload_receipt: i64,
    /// The record, the carrier facts and the Julian day of its D card.
    replay: (Record, crate::change_record::Carrier, f64),
}

/// One new artifact entity of a write, after its checks.
struct Fresh<'a> {
    /// The derived creation.
    creation: Creation,
    /// The native name of the creation.
    name: String,
    /// The creation bytes.
    bytes: &'a [u8],
    /// The Gest ID of the entity.
    key: String,
    /// The title of the entity.
    title: String,
}

/// One record of a write, after its checks.
struct Planned {
    /// The record.
    record: Record,
    /// The canonical payload bytes.
    payload: Vec<u8>,
    /// The payload hash.
    hash: String,
    /// The Gest ID of the target entity.
    key: String,
    /// The title of the target entity.
    title: String,
    /// The carrier bytes, with the D card that ENC-07 gives.
    carrier: Vec<u8>,
    /// The native name of the carrier.
    carrier_name: String,
    /// The statement and the values of each derived row of a change, a link, a version or
    /// a point. A declaration of a compartment has none here.
    rows: Vec<(&'static str, Vec<Value>)>,
}

/// Give the D card of the next carrier on a K.
/// # Arguments
/// * `asked` - The earliest D card that the write asks for.
/// * `latest` - The D card of the newest artifact of the K.
/// # Returns
/// `asked`, or one nanosecond after `latest` when `asked` does not pass it (ENC-07).
/// # Errors
/// Refuses a date out of range.
pub(super) fn next_carrier_date(
    asked: NativeDate,
    latest: NativeDate,
) -> Result<NativeDate, StorageError> {
    let next = NativeDate::from_epoch_nanos(latest.epoch_nanos() + 1)
        .map_err(|_| StorageError::state("the date of the carrier is out of range"))?;
    Ok(asked.max(next))
}

/// Give the refusal of a carrier that cannot be built.
/// # Arguments
/// * `error` - Why the carrier cannot be built.
/// # Returns
/// The refusal.
pub(super) fn carrier_refusal(error: crate::change_record::CarrierError) -> StorageError {
    StorageError::state(error.0)
}

/// Read a stored point by its payload hash.
/// # Arguments
/// * `tx` - The transaction.
/// * `principal` - The authenticated owner.
/// * `payload` - The payload hash of the point.
/// * `work` - The operation's content ledger.
/// # Returns
/// The point.
/// # Errors
/// Refuses a payload that is no valid point with [`DIFFERS`], exhausted ceilings and SQL
/// failures.
pub(super) async fn valid_point(
    tx: &mut WriteTransaction<'_>,
    principal: &Principal,
    payload: &str,
    work: &mut Budget,
) -> Result<ChangePoint, StorageError> {
    let (_, _, bytes) = tx.recorded_content(principal, payload, work).await?;
    // `g_change_point` names only point payloads, so the record is always a point.
    match valid_record(&bytes, payload)? {
        Record::ChangePoint(point) => Some(point),
        _ => None,
    }
    .ok_or(StorageError::state(DIFFERS))
}

/// Read the RID and the native name of each artifact of one ticket, the creation first.
/// # Arguments
/// * `tx` - The transaction.
/// * `ticket` - The K of the ticket.
/// * `work` - The operation's content ledger.
/// # Returns
/// The artifacts, in RID order.
/// # Errors
/// Refuses exhausted ceilings and SQL failures.
pub(super) async fn ticket_artifacts(
    tx: &mut WriteTransaction<'_>,
    ticket: &str,
    work: &mut Budget,
) -> Result<Vec<(i64, String)>, StorageError> {
    let rows = bounded_rows(
        tx,
        TICKET_ARTIFACTS,
        vec![Value::Text(format!("tkt-{ticket}"))],
        usize::MAX,
        256,
        work,
    )
    .await?;
    rows.iter()
        .map(|row| Ok((integer(row.first())?, text(row.get(1))?)))
        .collect()
}

/// Read the K of the task of one Gest ID.
/// # Arguments
/// * `tx` - The transaction.
/// * `key` - The Gest ID of the task.
/// * `work` - The operation's content ledger.
/// # Returns
/// The K, or `None` when no task has the ID.
/// # Errors
/// Refuses two tickets of one ID, exhausted ceilings and SQL failures.
pub(super) async fn task_ticket(
    tx: &mut WriteTransaction<'_>,
    key: &str,
    work: &mut Budget,
) -> Result<Option<String>, StorageError> {
    let json = serde_json::Value::String(key.to_owned()).to_string();
    let rows = bounded_rows(tx, TASK_TICKET, vec![Value::Text(json)], 2, 256, work).await?;
    match rows.as_slice() {
        [] => Ok(None),
        [row] => text(row.first()).map(Some),
        _ => Err(StorageError::state(format!(
            "two tickets hold the task {key}"
        ))),
    }
}

impl WriteTransaction<'_> {
    /// Store new artifact entities, records and local registry rows in the open write
    /// transaction, with the checks of [`LocalOwnerRepository::write_private_records`].
    ///
    /// The caller ran the checks of each command first, and runs them again after.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `request` - The entities, records, date, user and local rows.
    /// * `admission` - The admission ceilings, for the bytes of one row.
    /// * `budget` - The call's content ledger.
    /// * `parse` - The call's parser ledger.
    /// * `sql` - The call's SQL ledger.
    /// # Returns
    /// The reference of each record, in the order of the request.
    /// # Errors
    /// Gives the refusals of [`LocalOwnerRepository::write_private_records`].
    pub(super) async fn store_private_records(
        &mut self,
        principal: &Principal,
        request: &PrivateRecordWrite<'_>,
        admission: AdmissionLimits,
        budget: &mut Budget,
        parse: &mut ParseWork,
        sql: &mut SqlWork,
    ) -> Result<Vec<RecordReference>, StorageError> {
        let tx = self;
        let host = principal.repository.clone();
        // The new entities, by K.
        let mut fresh: BTreeMap<String, Fresh<'_>> = BTreeMap::new();
        for bytes in request.entities {
            let creation = derive_creation(tx, bytes, parse, budget).await?;
            let IssueRecord::Artifact(artifact) = &creation.record else {
                return Err(StorageError::state(
                    "the private record store stores artifact entities only",
                ));
            };
            let (key, title) = (artifact.gest_id.to_string(), artifact.title.clone());
            let name = native_name(bytes, budget)?;
            tx.preflight_creation(&creation, &name, budget, sql).await?;
            let k = creation.ticket_id.clone();
            if fresh
                .insert(
                    k,
                    Fresh {
                        creation,
                        name,
                        bytes,
                        key,
                        title,
                    },
                )
                .is_some()
            {
                return Err(StorageError::state("two new entities share one ticket"));
            }
        }
        let mut anchors: BTreeMap<String, String> = BTreeMap::new();
        let mut git = BTreeSet::new();
        // The object format of each Git entry and the ID of each native compartment.
        let mut formats = BTreeMap::new();
        let mut natives = BTreeSet::new();
        for (row, declaration) in tx.declared_entries(principal, budget).await? {
            if let (Backend::Git, Some(format)) = (declaration.backend, declaration.object_format) {
                formats.insert(text(row.first())?, format);
            }
            if declaration.backend == Backend::Native {
                natives.insert(text(row.first())?);
            }
            if declaration.backend == Backend::Git {
                git.insert(text(row.first())?);
            }
            for anchor in declaration.anchor_commits {
                anchors.insert(anchor, text(row.first())?);
            }
        }
        // The D card of the newest artifact of each K that a record of this write targets.
        let mut latest: BTreeMap<String, NativeDate> = fresh
            .iter()
            .map(|(k, entity)| (k.clone(), entity.creation.date))
            .collect();
        // Each reference is known, or waits for the carrier of a planned record.
        let mut slots: Vec<Result<RecordReference, usize>> = Vec::new();
        let mut planned: Vec<Planned> = Vec::new();
        let mut declared = BTreeSet::new();
        // The declaration of each new change, by K, and the relation ID of each new link.
        let mut changes: BTreeMap<String, RecordRef> = BTreeMap::new();
        let mut relations = BTreeSet::new();
        // The versions of each change of this write, by K.
        let mut new_versions: BTreeMap<String, Vec<RecordRef>> = BTreeMap::new();
        // The finished versions of a done mark of this write, and the tasks of its
        // `implements` links, by K.
        let mut new_dones: BTreeMap<String, Vec<RecordRef>> = BTreeMap::new();
        let mut new_implemented: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        // The tasks of each `planned_for` link of this write, and the key of each change of
        // a done mark or an `implements` link of this write, by K.
        let mut new_linked: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut finishing: BTreeMap<String, String> = BTreeMap::new();
        let width = admission.parser.input_bytes;
        for record in request.records {
            let payload = encode_checked(record)
                .map_err(|why| StorageError::state(format!("the record is not valid: {why}")))?;
            let hash = payload_hash(&payload);
            let k = record.target_k().to_owned();
            let kind = record.kind();
            let existing = bounded_rows(
                tx,
                VALID_RECORD,
                vec![
                    Value::Text(hash.clone()),
                    Value::Text(kind.as_str().into()),
                    Value::Text(k.clone()),
                ],
                1,
                256,
                budget,
            )
            .await?;
            if let Some(carrier) = existing.first().and_then(|row| row.first()) {
                slots.push(Ok(RecordReference {
                    carrier: text(Some(carrier))?,
                    payload: hash,
                }));
                continue;
            }
            if let Some(index) = planned.iter().position(|plan| plan.hash == hash) {
                slots.push(Err(index));
                continue;
            }
            let entity = fresh.get(&k);
            // A version, a point, a done mark and an `implements` link target a stored change.
            let stored = match (entity, record) {
                (
                    None,
                    Record::ChangeVersion(_)
                    | Record::ChangePoint(_)
                    | Record::ChangeDone(_)
                    | Record::Implements(_),
                ) => tx.stored_change(principal, &k, budget).await?,
                _ => None,
            };
            let (key, title, own) = match (entity, &stored) {
                (Some(entity), _) => (
                    entity.key.clone(),
                    entity.title.clone(),
                    vec![(0, entity.name.clone())],
                ),
                (None, Some((key, _))) => (key.clone(), String::new(), Vec::new()),
                (None, None) => {
                    return Err(StorageError::state(format!(
                        "a record of this build is stored with its new entity, or a version, a point, a done mark or an implements link with its stored change, and the ticket {k} is neither"
                    )));
                }
            };
            if stored.is_some() && !latest.contains_key(&k) {
                let newest = tx
                    .newest_on(principal, &k, admission, budget, parse)
                    .await?;
                latest.insert(k.clone(), newest);
            }
            let declared_hash = entity.and_then(|entity| entity.creation.declaration());
            let paths = entity.and_then(|entity| entity.creation.paths());
            let registry = declared_hash.is_some() || paths.is_some();
            let ticket = TicketFacts {
                key: &key,
                ticket: &k,
                host: &host,
                artifacts: &own,
                before: None,
            };
            let rows = match record {
                Record::Compartment(declaration) => {
                    if declaration.registry.key != key
                        || declaration.registry.repository_id != host
                        || declared_hash.as_deref() != Some(hash.as_str())
                    {
                        return Err(StorageError::state(format!(
                            "the declaration {hash} is not the one that the entity {key} names"
                        )));
                    }
                    check_paths_for(declaration, paths.as_deref(), &key)?;
                    for anchor in &declaration.anchor_commits {
                        if let Some(owner) = anchors.insert(anchor.clone(), key.clone()) {
                            return Err(StorageError::state(format!(
                                "the registry entry {owner} already holds the anchor commit {anchor}"
                            )));
                        }
                    }
                    declared.insert(k.clone());
                    Vec::new()
                }
                Record::LogicalChange(change) => {
                    check_change(change, &ticket, registry, &git)?;
                    if changes.contains_key(&k) {
                        return Err(StorageError::state(format!(
                            "the change {key} gets two declarations, and this build writes one"
                        )));
                    }
                    vec![(
                        CHANGE,
                        vec![
                            Value::Text(key.clone()),
                            Value::Text(k.clone()),
                            Value::Text(declaration_heads(&hash)),
                        ],
                    )]
                }
                Record::PlannedFor(link) => {
                    let task = match task_ticket(tx, &link.issue.key, budget).await? {
                        Some(ticket) if ticket == link.issue.ticket_uuid => {
                            Some(ticket_artifacts(tx, &ticket, budget).await?)
                        }
                        _ => None,
                    };
                    check_link(
                        link,
                        &ticket,
                        changes.get(&k),
                        task.as_deref()
                            .map(|artifacts| (link.issue.key.as_str(), artifacts)),
                    )?;
                    new_linked
                        .entry(k.clone())
                        .or_default()
                        .insert(link.issue.key.clone());
                    let held = bounded_scalar(
                        tx,
                        "SELECT count(*) FROM g_change_issue WHERE relation_id=?1",
                        vec![Value::Text(link.relation_id.clone())],
                        budget,
                    )
                    .await?;
                    if held != 0 || !relations.insert(link.relation_id.clone()) {
                        return Err(StorageError::state(format!(
                            "the relation ID {} names another link",
                            link.relation_id
                        )));
                    }
                    vec![(
                        CHANGE_ISSUE,
                        vec![
                            Value::Text(hash.clone()),
                            Value::Text(key.clone()),
                            Value::Text(link.relation_id.clone()),
                            Value::Text(link.issue.key.clone()),
                            Value::Text(link.issue.ticket_uuid.clone()),
                        ],
                    )]
                }
                Record::ChangeDone(done) => {
                    let mut known = tx.stored_versions(&k, budget).await?;
                    known.extend(new_versions.get(&k).into_iter().flatten().cloned());
                    let earlier = tx.stored_done(principal, &k, budget).await?.is_some()
                        || new_dones.contains_key(&k);
                    check_done(done, &ticket, stored.is_some(), &known, earlier)?;
                    new_dones.insert(k.clone(), done.versions.clone());
                    finishing.insert(k.clone(), key.clone());
                    let row = done_row(done, &hash, &key);
                    vec![(CHANGE_DONE, row.into_iter().skip(1).collect())]
                }
                Record::Implements(link) => {
                    // A later link could name only a task that a link of the done mark names
                    // already, or no task of the change, so a link comes with its done mark.
                    let finished = new_dones.get(&k).cloned();
                    let task = match task_ticket(tx, &link.issue.key, budget).await? {
                        Some(ticket) if ticket == link.issue.ticket_uuid => {
                            Some(ticket_artifacts(tx, &ticket, budget).await?)
                        }
                        _ => None,
                    };
                    let linked = bounded_rows(
                        tx,
                        LINKED_TO,
                        vec![Value::Text(key.clone())],
                        usize::MAX,
                        256,
                        budget,
                    )
                    .await?;
                    let linked: BTreeSet<String> = texts(&linked)?.into_iter().collect();
                    let held = bounded_rows(
                        tx,
                        IMPLEMENTED,
                        vec![Value::Text(key.clone())],
                        usize::MAX,
                        256,
                        budget,
                    )
                    .await?;
                    let implemented = new_implemented.entry(k.clone()).or_default();
                    implemented.extend(texts(&held)?);
                    check_implements(
                        link,
                        &ticket,
                        &ImplementsFacts {
                            done: finished.as_deref(),
                            task: task
                                .as_deref()
                                .map(|artifacts| (link.issue.key.as_str(), artifacts)),
                            linked: &linked,
                            implemented,
                        },
                    )?;
                    implemented.insert(link.issue.key.clone());
                    tx.fresh_relation(&mut relations, &link.relation_id, budget)
                        .await?;
                    let row = issue_row(&hash, &key, &link.relation_id, "implements", &link.issue);
                    vec![(
                        CHANGE_IMPLEMENTS,
                        vec![
                            row[1].clone(),
                            row[2].clone(),
                            row[3].clone(),
                            row[5].clone(),
                            row[6].clone(),
                        ],
                    )]
                }
                Record::ChangeVersion(version) => {
                    let source = stored.as_ref().map(|(_, source)| source);
                    let native = tx.native_commit(version, width, budget).await?;
                    check_version(version, &ticket, source, &formats, native.as_ref())?;
                    vec![(CHANGE_COMMIT, commit_row(version, &hash, &key))]
                }
                Record::ChangePoint(point) => {
                    let mut known = tx.stored_versions(&k, budget).await?;
                    known.extend(new_versions.get(&k).into_iter().flatten().cloned());
                    let checkins = tx.member_checkins(point, width, budget).await?;
                    let mut tasks = BTreeMap::new();
                    for member in &point.members {
                        let Member::State { state, .. } = member else {
                            continue;
                        };
                        let held = task_ticket(tx, &state.key, budget).await?;
                        if held.as_deref() == Some(state.ticket_uuid.as_str()) {
                            let task = tx
                                .prove_task(principal, &state.ticket_uuid, admission, budget, parse)
                                .await?;
                            let artifacts =
                                ticket_artifacts(tx, &state.ticket_uuid, budget).await?;
                            let facts = TaskFacts {
                                key: state.key.clone(),
                                project: task.project_id.to_string(),
                                artifacts,
                            };
                            tasks.insert(state.ticket_uuid.clone(), facts);
                        }
                    }
                    check_point(
                        point,
                        &ticket,
                        &PointFacts {
                            declared: stored.is_some(),
                            versions: &known,
                            natives: &natives,
                            checkins: &checkins,
                            tasks: &tasks,
                        },
                    )?;
                    let family = tx
                        .point_family(principal, &point.relation_id, budget)
                        .await?;
                    check_successor(point, &k, &key, family.as_ref())?;
                    if family.is_none() {
                        tx.fresh_relation(&mut relations, &point.relation_id, budget)
                            .await?;
                    }
                    let mut rows: Vec<(&str, Vec<Value>)> = point_rows(point, &hash, &key)
                        .into_iter()
                        .map(|row| (CHANGE_POINT, row))
                        .collect();
                    for head in &point.supersedes {
                        rows.push((
                            CHANGE_SUPERSEDES,
                            vec![Value::Text(hash.clone()), Value::Text(head.payload.clone())],
                        ));
                    }
                    rows
                }
            };
            let held = bounded_rows(
                tx,
                BLOB_ROW,
                vec![Value::Text(hash.clone())],
                1,
                256,
                budget,
            )
            .await?;
            if !held.is_empty() {
                return Err(StorageError::state(format!(
                    "the payload {hash} is already stored, but not as a record on the ticket {k}"
                )));
            }
            // The D card of the carrier follows the newest artifact of its K (ENC-07).
            let date = next_carrier_date(request.date, latest[&k])?;
            latest.insert(k.clone(), date);
            let carrier =
                carrier_bytes(kind, &hash, &k, date, request.user).map_err(carrier_refusal)?;
            let carrier_name = native_name(&carrier, budget)?;
            if kind == RecordKind::ChangeVersion {
                new_versions.entry(k.clone()).or_default().push(RecordRef {
                    carrier: carrier_hash(&carrier),
                    payload: hash.clone(),
                });
            }
            if kind == RecordKind::LogicalChange {
                changes.insert(
                    k.clone(),
                    RecordRef {
                        carrier: carrier_hash(&carrier),
                        payload: hash.clone(),
                    },
                );
            }
            slots.push(Err(planned.len()));
            planned.push(Planned {
                record: record.clone(),
                payload,
                hash,
                key,
                title,
                carrier,
                carrier_name,
                rows,
            });
        }
        // The rule of the full proof: a done mark with a version has an `implements` link to
        // each task of its change, and a done mark with none has no link (COMP-04, COMP-T21).
        for (k, key) in &finishing {
            let finished = new_dones.get(k).map(Vec::as_slice).unwrap_or_default();
            let linked = bounded_rows(
                tx,
                LINKED_TO,
                vec![Value::Text(key.clone())],
                usize::MAX,
                256,
                budget,
            )
            .await?;
            let mut wanted: BTreeSet<String> = texts(&linked)?.into_iter().collect();
            wanted.extend(new_linked.get(k).into_iter().flatten().cloned());
            let mut implemented = match new_implemented.get(k) {
                Some(tasks) => tasks.clone(),
                None => BTreeSet::new(),
            };
            let held = bounded_rows(
                tx,
                IMPLEMENTED,
                vec![Value::Text(key.clone())],
                usize::MAX,
                256,
                budget,
            )
            .await?;
            implemented.extend(texts(&held)?);
            check_complete(key, finished, &wanted, &implemented)?;
        }
        for (k, Fresh { creation, .. }) in &fresh {
            if creation.declaration().is_some() && !declared.contains(k) {
                return Err(StorageError::state(format!(
                    "the new registry entity on the ticket {k} needs its declaration in the same write"
                )));
            }
        }
        if planned
            .iter()
            .any(|plan| plan.record.kind() == RecordKind::Compartment)
        {
            let stored = bounded_scalar(
                tx,
                "SELECT count(*) FROM g_compartment WHERE declaration_payload IS NOT NULL",
                vec![],
                budget,
            )
            .await?;
            let stored = bounded_rows(
                tx,
                LABELS,
                vec![],
                usize::try_from(stored).unwrap_or(0).saturating_add(1),
                proof_row_bytes(admission),
                budget,
            )
            .await?;
            let mut labels = texts(&stored)?;
            labels.extend(
                planned
                    .iter()
                    .filter(|plan| plan.record.kind() == RecordKind::Compartment)
                    .map(|plan| plan.title.clone()),
            );
            check_labels(labels.iter().map(String::as_str))?;
        }
        if fresh.is_empty()
            && planned.is_empty()
            && request.locations.is_empty()
            && request.defaults.is_empty()
        {
            return Ok(slots.into_iter().flatten().collect());
        }
        // A receive record holds the artifacts of the write. A write of local rows alone
        // stores no artifact, so it writes none, and the proof finds no empty receipt.
        if !fresh.is_empty() || !planned.is_empty() {
            tx.execute_bound(
                "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
                vec![],
            )
            .await?;
            tx.execute_bound(super::GOSSIL_RECEIVE, vec![]).await?;
        }
        for Fresh {
            creation,
            name,
            bytes,
            ..
        } in fresh.values()
        {
            tx.store_creation(principal, bytes, creation, name, budget, sql)
                .await?;
        }
        let mut native = Vec::new();
        for plan in &planned {
            let k = plan.record.target_k().to_owned();
            let kind = plan.record.kind();
            let payload_rid = tx
                .put_private_file_content_budget_with_sql(
                    principal,
                    &plan.hash,
                    &plan.payload,
                    budget,
                    sql,
                )
                .await?;
            let rid = tx
                .put_private_file_content_budget_with_sql(
                    principal,
                    &plan.carrier_name,
                    &plan.carrier,
                    budget,
                    sql,
                )
                .await?;
            for stored in [payload_rid, rid] {
                tx.execute_bound(
                    "UPDATE blob SET rcvid=(SELECT max(rcvid) FROM rcvfrom) WHERE rid=?1",
                    vec![Value::Integer(stored)],
                )
                .await?;
            }
            let parsed = parse_recording_budgeted(tx, &plan.carrier, parse, budget).await?;
            let mtime = super::native_stored_date(parsed.date().unwrap_or_default());
            let name = filename(kind.as_str(), &plan.hash);
            tx.execute_bound(
                ATTACHMENT,
                vec![
                    Value::Integer(rid),
                    mtime.clone(),
                    Value::Text(plan.hash.clone()),
                    Value::Text(k.clone()),
                    Value::Text(name.clone()),
                    Value::Text(request.user.into()),
                ],
            )
            .await?;
            tx.execute_bound(
                LATEST,
                vec![Value::Text(k.clone()), Value::Text(name.clone())],
            )
            .await?;
            tx.execute_bound(
                EVENT,
                vec![
                    mtime,
                    Value::Integer(rid),
                    Value::Text(request.user.into()),
                    Value::Text(attachment_comment(&plan.hash, &name, &k)),
                ],
            )
            .await?;
            tx.execute_bound(
                CHANGE_RECORD,
                vec![
                    Value::Text(plan.hash.clone()),
                    Value::Text(kind.as_str().into()),
                    Value::Text(k.clone()),
                    Value::Text(plan.carrier_name.clone()),
                    Value::Text(plan.key.clone()),
                ],
            )
            .await?;
            // The plan refused every other kind.
            if let Record::Compartment(_) = &plan.record {
                // A declaration always gives its row.
                let row = derived_rows(&plan.record, &plan.title, &plan.hash).unwrap_or_default();
                // D3: a registry entry is private, so it gets no config row. A stale row of
                // its name makes the check below refuse the write.
                if row.get(5) == Some(&Value::Text("native".into())) {
                    native.extend(row.get(2).and_then(Value::as_text).cloned());
                }
                tx.execute_bound(COMPARTMENT, row.into_iter().skip(1).collect())
                    .await?;
            }
            for (statement, values) in &plan.rows {
                tx.execute_bound(statement, values.clone()).await?;
            }
        }
        for location in request.locations {
            tx.execute_bound("INSERT INTO g_source_location(owner_id,location_id,registry_id,root_path_hex,common_dir_hex,device,inode) VALUES(?1,?2,?3,?4,?5,?6,?7)", vec![Value::Text(principal.owner.clone()), Value::Text(location.location_id.clone()), Value::Text(location.registry_id.clone()), Value::Text(location.root_path_hex.clone()), Value::Text(location.common_dir_hex.clone()), Value::Text(location.device.clone()), Value::Text(location.inode.clone())]).await?;
        }
        for default in request.defaults {
            tx.execute_bound(
                "INSERT INTO g_git_checkout(owner_id,git_registry_id,path) VALUES(?1,?2,?3)",
                vec![
                    Value::Text(principal.owner.clone()),
                    Value::Text(default.registry_id.clone()),
                    Value::Text(default.path.clone()),
                ],
            )
            .await?;
        }
        tx.admit_git_locations(principal, proof_row_bytes(admission), budget)
            .await?;
        let rows = bounded_rows(
            tx,
            ALL_COMPARTMENTS,
            vec![],
            usize::MAX,
            proof_row_bytes(admission),
            budget,
        )
        .await?;
        let published = tx.published_registry().await?;
        tx.check_compartment_config(&rows, &published, budget)
            .await?;
        tx.refuse_overlaps(&native, budget).await?;
        Ok(slots
            .into_iter()
            .map(|slot| {
                slot.unwrap_or_else(|index| RecordReference {
                    carrier: planned[index].carrier_name.clone(),
                    payload: planned[index].hash.clone(),
                })
            })
            .collect())
    }
}

impl LocalOwnerRepository {
    /// Store new artifact entities, records and local registry rows in one transaction.
    ///
    /// The call runs the checks of each command. It admits each creation, which must be
    /// an artifact entity, and each record, which must be of a kind of this build that
    /// targets a new entity of the write. A `compartment` declaration is stored with its
    /// new entity, whose `gossil_declaration` names its payload, and no two entries may
    /// share an anchor commit. A `logical_change` declaration follows the rules of a change,
    /// and a `planned_for` link follows the rules of a link and names a declaration of the same
    /// write. A record that already has a valid carrier on its K writes nothing and gives
    /// the reference of that carrier (ENC-04).
    ///
    /// It then writes one receive record, each entity in the order of its K, and for
    /// each new record its private payload, its private carrier with the native rows of
    /// stock Fossil 2.29, its `g_change_record` row and its derived row. It writes the
    /// location and default rows, checks them, runs the checks of each command again,
    /// and commits. A refusal writes nothing.
    /// # Arguments
    /// * `request` - The entities, records, date, user and local rows.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// The reference of each record, in the order of the request.
    /// # Errors
    /// Refuses a creation that is not an artifact entity, and a record of another kind with
    /// an `crate::storage::Unsupported` source. It refuses a record that targets no new
    /// artifact entity, a declaration that its entity does not name, a change or a link
    /// that breaks a rule, and an anchor or a label that an entry holds. It refuses a
    /// stored payload that is not a record of its K, and gives the refusals of the checks
    /// of each command and of the local rows, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, LocalOwnerRepository, PrivateRecordWrite,
    ///     RecordReference, StorageError};
    /// async fn store(owner: &mut LocalOwnerRepository, request: PrivateRecordWrite<'_>,
    ///     limits: IssueLimits) -> Result<Vec<RecordReference>, StorageError> {
    ///     owner.write_private_records(request, limits).await
    /// }
    /// ```
    pub async fn write_private_records(
        &mut self,
        request: PrivateRecordWrite<'_>,
        limits: IssueLimits,
    ) -> Result<Vec<RecordReference>, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            tx.require_recording_empty_tables().await?;
            let refs = tx
                .store_private_records(
                    &self.principal,
                    &request,
                    limits.admission,
                    &mut budget,
                    &mut parse,
                    &mut sql,
                )
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            Ok(refs)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }

    /// List every declared registry entry, with its anchors and its local locations.
    ///
    /// The call runs the checks of each command, and reads the `g_compartment` row and
    /// the declaration of each entry and the `g_source_location` rows of the owner. It
    /// checks each entry that it gives against what it parses. It proves the ticket of each
    /// entry as `gos v verify --issue` does. It refuses a `g_compartment` row that differs
    /// from the row that the declaration and the title of the ticket give. It runs the
    /// checks of `WriteTransaction::admit_locations` on the local rows, and the check of
    /// the config rows of the compartments. It changes nothing.
    /// # Arguments
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// Each entry, in the order of its registry ID.
    /// # Errors
    /// Fails with the refusals of the checks of each command, a declaration that is not
    /// a valid record, and a ticket that its proof refuses. Refuses a `g_compartment` row
    /// that differs, with the message `stored compartment rows differ from the repository`.
    /// Also refuses a local row or a config row that breaks a rule, exhausted ceilings and
    /// SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, SourceEntry, StorageError};
    /// async fn list(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<Vec<SourceEntry>, StorageError> {
    ///     owner.source_entries(limits).await
    /// }
    /// ```
    pub async fn source_entries(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<Vec<SourceEntry>, StorageError> {
        self.registry_read(limits).await.map(|(entries, _)| entries)
    }

    /// List every compartment: `main`, `issues` when a project exists, and each registry
    /// entry, with the privacy of its config row and the patterns of a native compartment.
    ///
    /// The call makes the checks of [`Self::source_entries`], and changes nothing.
    /// # Arguments
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// Each compartment, in the order of its ID.
    /// # Errors
    /// Gives the refusals of [`Self::source_entries`].
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, CompartmentEntry, LocalOwnerRepository, StorageError};
    /// async fn list(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<Vec<CompartmentEntry>, StorageError> {
    ///     owner.compartments(limits).await
    /// }
    /// ```
    pub async fn compartments(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<Vec<CompartmentEntry>, StorageError> {
        self.registry_read(limits).await.map(|(_, all)| all)
    }

    /// Give every tracked path of every working copy, once each, in byte order.
    ///
    /// The call runs the checks of each command, and changes nothing. `gos v compartment
    /// new` reads the paths for the check of point s of the compartment addressing
    /// amendment.
    /// # Arguments
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// The paths.
    /// # Errors
    /// Gives the refusals of the checks of each command, exhausted ceilings and SQL
    /// failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, StorageError};
    /// async fn paths(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<Vec<String>, StorageError> {
    ///     owner.known_paths(limits).await
    /// }
    /// ```
    pub async fn known_paths(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<Vec<String>, StorageError> {
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.tracked_paths(&mut budget).await
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Read and check the registry, for [`Self::source_entries`] and [`Self::compartments`].
    /// # Arguments
    /// * `limits` - Finite content and parser ceilings for the whole call.
    /// # Returns
    /// The registry entries, and every compartment.
    /// # Errors
    /// Gives the refusals of [`Self::source_entries`].
    async fn registry_read(
        &mut self,
        limits: AdmissionLimits,
    ) -> Result<(Vec<SourceEntry>, Vec<CompartmentEntry>), StorageError> {
        let (_, mut budget, mut parse) = super::verification::proof_ledgers(limits)?;
        let row_bytes = proof_row_bytes(limits);
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            let mut entries = Vec::new();
            let mut git = BTreeSet::new();
            let published = tx.published_registry().await?;
            for (row, declaration) in tx.declared_entries(&self.principal, &mut budget).await? {
                let registry_id = text(row.first())?;
                let ticket = text(row.get(4))?;
                let payload = text(row.get(5))?;
                // The printed label is the title of the ticket, and the other printed
                // fields come from the declaration that the ticket names.
                let (issue, fields) = tx.prove_creation(&self.principal, &ticket, limits, &mut budget, &mut parse).await?;
                let differs = || StorageError::state(COMPARTMENT_DIFFERS);
                let IssueRecord::Artifact(artifact) = &issue.record else {
                    return Err(differs());
                };
                let expected = derived_rows(&Record::Compartment(declaration.clone()), &artifact.title, &payload);
                let held = bounded_rows(&mut tx, COMPARTMENT_ROW, vec![Value::Text(registry_id.clone())], 2, row_bytes, &mut budget).await?;
                if fields.declaration.as_deref() != Some(payload.as_str()) || artifact.gest_id.to_string() != registry_id || expected.as_ref().map(|row| vec![row.clone()]) != Some(held) {
                    return Err(differs());
                }
                check_paths_for(&declaration, fields.paths.as_deref(), &registry_id)?;
                let backend = text(row.get(2))?;
                if backend == "git" {
                    git.insert(registry_id.clone());
                }
                let role = expected.as_ref().and_then(|row| row.get(3)).and_then(Value::as_text).cloned().unwrap_or_default();
                let locations = bounded_rows(&mut tx, "SELECT location_id,registry_id,root_path_hex,common_dir_hex,device,inode FROM g_source_location WHERE owner_id=?1 AND registry_id=?2 ORDER BY location_id", vec![Value::Text(self.principal.owner.clone()), Value::Text(registry_id.clone())], usize::MAX, 1 << 16, &mut budget).await?;
                let locations = locations.iter().map(|row| Ok(SourceLocation {
                    location_id: text(row.first())?,
                    registry_id: text(row.get(1))?,
                    root_path_hex: text(row.get(2))?,
                    common_dir_hex: text(row.get(3))?,
                    device: text(row.get(4))?,
                    inode: text(row.get(5))?,
                })).collect::<Result<Vec<_>, StorageError>>()?;
                let default_path = bounded_rows(&mut tx, "SELECT path FROM g_git_checkout WHERE owner_id=?1 AND git_registry_id=?2", vec![Value::Text(self.principal.owner.clone()), Value::Text(registry_id.clone())], 1, 1 << 16, &mut budget).await?;
                let default_path = default_path.first().map(|row| text(row.first())).transpose()?;
                let currents = bounded_rows(&mut tx, "SELECT x.location_id,x.change_key FROM g_current_change x JOIN g_source_location l ON l.owner_id=x.owner_id AND l.location_id=x.location_id WHERE x.owner_id=?1 AND l.registry_id=?2 ORDER BY x.location_id", vec![Value::Text(self.principal.owner.clone()), Value::Text(registry_id.clone())], usize::MAX, 1 << 10, &mut budget).await?;
                let currents = currents.iter().map(|row| Ok((text(row.first())?, text(row.get(1))?))).collect::<Result<Vec<_>, StorageError>>()?;
                entries.push(SourceEntry {
                    shared: published.contains(&registry_id),
                    registry_id,
                    label: artifact.title.clone(),
                    backend,
                    role,
                    paths: fields.paths,
                    object_format: row.get(3).and_then(Value::as_text).cloned(),
                    ticket,
                    declaration: payload,
                    anchors: declaration.anchor_commits,
                    locations,
                    default_path,
                    currents,
                });
            }
            check_labels(entries.iter().map(|entry| entry.label.as_str()))?;
            tx.admit_locations(&self.principal, &git, row_bytes, &mut budget).await?;
            let rows = bounded_rows(&mut tx, ALL_COMPARTMENTS, vec![], usize::MAX, row_bytes, &mut budget).await?;
            tx.check_compartment_config(&rows, &published, &mut budget).await?;
            let mut all = Vec::new();
            for row in &rows {
                let field = |at: usize| row.get(at).and_then(Value::as_text).cloned();
                let id = field(1).unwrap_or_default();
                let entry = entries.iter().find(|entry| entry.registry_id == id);
                all.push(CompartmentEntry {
                    name: field(2).unwrap_or_default(),
                    role: field(3).unwrap_or_default(),
                    store: field(4).unwrap_or_default(),
                    // D2: the privacy of the registry, which the config row of a shared
                    // compartment repeats, as the check above proved.
                    privacy: privacy_of(row, &published).to_owned(),
                    ticket: entry.map(|entry| entry.ticket.clone()),
                    paths: entry.and_then(|entry| entry.paths.clone()),
                    id,
                });
            }
            Ok((entries, all))
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}

#[cfg(test)]
#[path = "../../tests/support/storage_change_store.rs"]
mod tests;
