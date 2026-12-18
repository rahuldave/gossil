//! Store and replay private Gest task and project tickets in a catalog 25 repository.
//!
//! See the [issue ticket guide](https://rahuldave.com/gossil/issue-ticket.html) for
//! the rows, the limits of this build and a library example.
//!
//! A writer call takes the creation artifact of one task or project, as
//! [`crate::task_ticket::task_creation_bytes`] or
//! [`crate::gest_ticket::project_creation_bytes`] emits it. In one exclusive
//! transaction it writes the `rcvfrom`, `blob`, `private`, `tag`, `tagxref`,
//! `ticket`, `ticketchng` and `event` rows, which stock Fossil 2.29 writes when it
//! receives that ticket as a private artifact. It adds one typed row in
//! `g_gest_tasks` or `g_gest_projects`. A reader call takes a ticket ID, derives the
//! ticket state again from its one stored artifact, and checks that every stored
//! row equals that state.
//!
//! The rows follow Fossil `manifest.c:2597-2604` and `2137-2225`, `tkt.c:272-427`
//! and `450-497`, `tag.c` `tag_insert`, and `content.c` `content_put_ex`, at
//! b3a1c8efb2731dffbd5cc38c58ac349746de6da6. Fossil is Copyright D. Richard Hipp
//! and contributors, and the frozen source evidence keeps its BSD two-clause
//! license.
//!
//! This build supports one shape only. Each ticket ID has one creation artifact,
//! and the ticket is private. A text field may hold `[`, and the writer stores it
//! as written. It writes no selector, tag, link, `backlink`, audit or undo row.
//!
//! The writer and the readers run the checks of each command in their own
//! transaction. The cost of those checks does not grow with the history. The
//! writer then checks the facts of its one write, which are the artifact, the
//! unused IDs and, for a task, its project.
//! [`LocalOwnerRepository::list_private_issues`] reads the typed rows. The
//! full proof of `gos v verify` derives every creation again and compares each row.
//!
//! [`LocalOwnerRepository::init_private_project`], which `gos i init` calls, also
//! binds the new project to the registered checkout, with one `g_project_binding`
//! row and one `g_checkout_project` row in the same transaction.
//! [`LocalOwnerRepository::bind_live_project`] binds another checkout to that one
//! live project, and [`LocalOwnerRepository::bound_project`] reads a binding. The
//! checks of each command accept both tables empty, or one row in each for each bound
//! checkout, all naming the same project that is not archived.
//!
//! ## Recommendations
//! Keep the ticket shapes that this module writes and the rows that admission expects
//! in this one module, so the writer and the validator cannot drift apart.
use super::recorded_history::{
    bounded_rows, bounded_scalar, charge_retained_text, native_name, parse_recording_budgeted,
    scalar_i64, validate_retained_rows,
};
use super::{AdmissionLimits, LocalOwnerRepository, ParseWork, Principal, StorageError};
use crate::artifact::{ArtifactType, ParsedArtifact};
use crate::gest_artifact_values::{ArtifactValueInputs, ArtifactValues, artifact_from_values};
use crate::gest_project_values::{ProjectValueInputs, ProjectValues, project_from_values};
use crate::gest_task_values::{TaskValueInputs, TaskValues, task_from_values};
use crate::native_date::NativeDate;
use crate::storage::{WriteTransaction, content::Budget, metered_query::SqlWork};
use libsql::Value;
use std::collections::BTreeSet;

/// The `scope_key` of every typed row of this build, which names the owner's combined scope.
const SCOPE: &str = "combined";

/// Give the ceiling of one row that the proof of the issues and records reads. It is twice
/// the largest artifact, and room for the other columns. A write that checks the same
/// rows uses the same ceiling.
/// # Arguments
/// * `limits` - The admission ceilings.
/// # Returns
/// The ceiling in bytes.
pub(super) fn proof_row_bytes(limits: AdmissionLimits) -> usize {
    limits
        .parser
        .input_bytes
        .saturating_mul(2)
        .saturating_add(512)
}

/// Insert the row of the implicit compartment `main`, whose ID is the project code `?1`
/// of the host (CMP-T01). `gos v init` writes it with the repository.
pub(super) const MAIN_COMPARTMENT: &str = "INSERT INTO g_compartment(scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload) VALUES('combined',?1,'main','code','native','native',NULL,NULL,NULL)";

/// Insert the row of the implicit record compartment `issues` of the project whose Gest
/// ID is `?1` (CMP-T01). A project creation writes it in the same transaction.
const ISSUES_COMPARTMENT: &str = "INSERT INTO g_compartment(scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload) VALUES('combined',?1,'issues','issues','gest',NULL,NULL,NULL,NULL)";

/// Read every row of `g_compartment` in key order.
const COMPARTMENT_ROWS: &str = "SELECT scope_key,compartment_id,name,role,store,backend,object_format,registry_ticket,declaration_payload FROM g_compartment ORDER BY scope_key,compartment_id";

/// The refusal message for stored issue rows that differ from the replay of the artifacts.
const DIFFERS: &str = "stored issue rows differ from the ticket artifact";

/// Count the rows that hold the ticket ID, its tag, its artifact or its Gest ID.
///
/// The count is zero only when no row holds any of them. A Gest ID names one task or
/// one project or one artifact, never two of them. Each count uses an index or a primary key. The typed rows
/// are counted in the `combined` scope only, which is the scope of the key.
const HELD: &str = "SELECT (SELECT count(*) FROM ticket WHERE tkt_uuid=?1)+(SELECT count(*) FROM tag WHERE tagname=?2)+(SELECT count(*) FROM blob WHERE uuid=?3)+(SELECT count(*) FROM g_gest_tasks WHERE scope_key='combined' AND id=?4)+(SELECT count(*) FROM g_gest_projects WHERE scope_key='combined' AND id=?4)+(SELECT count(*) FROM g_gest_artifacts WHERE scope_key='combined' AND id=?4)";

/// Count the `combined` projects with an ID that are not archived. A new task needs one.
const OPEN_PROJECT: &str = "SELECT count(*) FROM g_gest_projects WHERE scope_key='combined' AND id=?1 AND archived_at IS NULL";

/// The refusal of a new task whose project the repository does not hold, or holds archived.
pub(crate) const TASK_PROJECT: &str =
    "a new task needs a project that the repository holds and that is not archived";

/// The refusal of the proof of one task whose project the repository does not hold.
///
/// The writer refuses a new task without its project. The full proof still admits
/// such a task, since only a change to the file can make one.
const NO_PROJECT: &str = "a stored task names a project that the repository does not hold";

/// Counts the rows of one issue that its proof reads by index, and the rows that may not name it.
///
/// The result is 1, 1, 1 and 0 for an issue whose tag `?1` with ID `?2` has one
/// `tagxref` row and whose artifact `?3` is private, with its row of the private
/// ledger. The last count adds the rows of
/// the `unclustered`, `leaf`, `phantom`, `orphan`, `backlink` and `cherrypick` tables
/// that name the artifact. It also adds the `attachment` rows whose target is the ticket
/// ID `?4`. It leaves out a private attachment on an artifact entity, which may be the
/// carrier of a record that the full proof admits. It leaves out a `backlink` row of a wiki page, whose source is a tag ID. It also
/// adds the `mlink` rows whose `mid` is the artifact, and the `plink` rows whose `pid`
/// or `cid` is the artifact.
///
/// A private file may hold the bytes of the artifact. A commit then uses the artifact
/// as the version of the file, as `fossil commit` does. An `mlink` row of the private
/// check-in names it as `fid` or `pid`, and an `unsent` row names it. A shared commit
/// refuses such a file.
///
/// So the count adds an `mlink` row whose `fid` or `pid` is the artifact only when its
/// `mid` is not a private check-in. It adds the `unsent` row only
/// when no `mlink` row of a private check-in names the artifact as `fid`. The full
/// proof checks those rows against the replay of the check-ins.
///
/// Each lookup uses an index or a primary key. No index reaches `mlink.pmid` or
/// `plink.baseid`, so only the full proof refuses a row that names the artifact there.
const ISSUE_ROWS: &str = "SELECT (SELECT count(*) FROM tag WHERE tagname=?1),(SELECT count(*) FROM tagxref WHERE tagid=?2),(SELECT count(*) FROM private p JOIN g_private_ledger g ON g.rid=p.rid WHERE p.rid=?3),(SELECT count(*) FROM unsent WHERE rid=?3 AND NOT EXISTS(SELECT 1 FROM mlink m JOIN private p ON p.rid=m.mid JOIN event e ON e.objid=m.mid WHERE m.fid=?3 AND e.type='ci'))+(SELECT count(*) FROM unclustered WHERE rid=?3)+(SELECT count(*) FROM leaf WHERE rid=?3)+(SELECT count(*) FROM phantom WHERE rid=?3)+(SELECT count(*) FROM orphan WHERE rid=?3)+(SELECT count(*) FROM backlink WHERE srcid=?3 AND srctype<>2)+(SELECT count(*) FROM attachment a WHERE a.target=?4 AND NOT (EXISTS(SELECT 1 FROM private p WHERE p.rid=a.attachid) AND EXISTS(SELECT 1 FROM ticket k WHERE k.tkt_uuid=?4 AND k.gossil_kind='artifact')))+(SELECT count(*) FROM mlink WHERE mid=?3)+(SELECT count(*) FROM mlink m WHERE m.fid=?3 AND NOT EXISTS(SELECT 1 FROM private p JOIN event e ON e.objid=p.rid WHERE p.rid=m.mid AND e.type='ci'))+(SELECT count(*) FROM mlink m WHERE m.pid=?3 AND NOT EXISTS(SELECT 1 FROM private p JOIN event e ON e.objid=p.rid WHERE p.rid=m.mid AND e.type='ci'))+(SELECT count(*) FROM plink WHERE pid=?3)+(SELECT count(*) FROM plink WHERE cid=?3)+(SELECT count(*) FROM cherrypick WHERE parentid=?3 OR childid=?3)";

/// Counts the rows of the creation of a published Git entry that its proof reads by index,
/// as [`ISSUE_ROWS`] counts them for a private issue.
///
/// The result is 1, 1, 0 and 0 for the creation `?3` of the ticket `?4`, whose tag `?1`
/// with ID `?2` has one `tagxref` row. The third count is the `private` row and the row of
/// the private ledger, and a published artifact has neither. The last count adds the
/// rows of `leaf`, `phantom`, `orphan`, `backlink`, `mlink`, `plink` and `cherrypick` that
/// name the creation, and each attachment of the ticket other than a public carrier of its
/// declaration with a public payload. The counts leave out `unclustered`, which may hold the
/// creation after the publish until a stock cluster takes it out. They also leave out
/// `unsent`, which the full proof compares.
const PUBLIC_ISSUE_ROWS: &str = "SELECT (SELECT count(*) FROM tag WHERE tagname=?1),(SELECT count(*) FROM tagxref WHERE tagid=?2),(SELECT count(*) FROM private WHERE rid=?3)+(SELECT count(*) FROM g_private_ledger WHERE rid=?3),(SELECT count(*) FROM leaf WHERE rid=?3)+(SELECT count(*) FROM phantom WHERE rid=?3)+(SELECT count(*) FROM orphan WHERE rid=?3)+(SELECT count(*) FROM backlink WHERE srcid=?3 AND srctype<>2)+(SELECT count(*) FROM attachment a WHERE a.target=?4 AND NOT (NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=a.attachid) AND NOT EXISTS(SELECT 1 FROM blob s JOIN private p ON p.rid=s.rid WHERE s.uuid=a.src) AND EXISTS(SELECT 1 FROM blob s WHERE s.uuid=a.src) AND EXISTS(SELECT 1 FROM ticket k WHERE k.tkt_uuid=?4 AND k.gossil_kind='artifact' AND k.gossil_paths IS NULL AND k.gossil_declaration='\"'||a.src||'\"' AND a.filename='gossil-compartment-'||a.src||'.json')))+(SELECT count(*) FROM mlink WHERE mid=?3)+(SELECT count(*) FROM mlink WHERE fid=?3)+(SELECT count(*) FROM mlink WHERE pid=?3)+(SELECT count(*) FROM plink WHERE pid=?3)+(SELECT count(*) FROM plink WHERE cid=?3)+(SELECT count(*) FROM cherrypick WHERE parentid=?3 OR childid=?3)";

/// The refusal of every ticket shape other than one private task or project creation.
const UNSUPPORTED: &str =
    "only one complete Gest task or project creation per ticket ID is supported in this build";

/// Ask for one private task or project ticket. No field grants owner authority.
pub struct PrivateIssueRequest<'a> {
    /// The complete creation artifact, as the task or project emitter writes it.
    pub artifact: &'a [u8],
}

/// Ask for the project of `issue init`, which is one private project creation bound to a checkout.
///
/// No field grants owner authority. The checkout must be the registered checkout of
/// the repository, with no project bound to it yet.
pub struct ProjectInitRequest<'a> {
    /// The complete project creation artifact, as the project emitter writes it.
    pub artifact: &'a [u8],
    /// The ID of the registered checkout that the project is bound to.
    pub checkout_id: &'a str,
}

/// Check the binding of projects to checkouts. Each checkout has at most one binding,
/// with one row in each table. Both rows name the registered checkout and the Gest
/// ID of one admitted project that is not archived, and the `g_project_binding` row
/// holds the exact root of the checkout. Every binding names the same project, the
/// one project of the repository. The result is 1 for such a state, and for two empty
/// tables, and 0 otherwise. Each ID and the root must be text. Open does not run the
/// foreign key check, so this check refuses a checkout ID of another type too.
const BINDING: &str = "SELECT (SELECT count(*) FROM g_project_binding)=(SELECT count(*) FROM g_checkout_project) AND (SELECT count(*) FROM g_project_binding)=(SELECT count(*) FROM g_project_binding b JOIN g_checkout_project p ON CAST(p.checkout_id AS BLOB)=CAST(b.checkout_id AS BLOB) AND CAST(p.project_id AS BLOB)=CAST(b.project_id AS BLOB) JOIN g_checkout c ON CAST(c.checkout_id AS BLOB)=CAST(b.checkout_id AS BLOB) AND CAST(c.root AS BLOB)=CAST(b.root AS BLOB) JOIN g_gest_projects g ON g.scope_key='combined' AND CAST(g.id AS BLOB)=CAST(b.project_id AS BLOB) AND g.archived_at IS NULL WHERE typeof(b.project_id)='text' AND typeof(b.root)='text' AND typeof(p.project_id)='text' AND typeof(b.checkout_id)='text' AND typeof(p.checkout_id)='text') AND (SELECT count(DISTINCT CAST(project_id AS BLOB)) FROM g_project_binding)<=1";

/// The refusal of an `issue init` write whose project, checkout or repository does not fit.
///
/// Gest binds the one live project of a repository when one exists, which
/// [`LocalOwnerRepository::bind_live_project`] does. This build creates a project only
/// in a repository that holds none.
const INIT_REFUSED: &str = "issue init needs one project creation, a registered checkout with no bound project, and a repository with no project";

/// Every finite ceiling of one issue ticket call.
#[derive(Clone, Copy)]
pub struct IssueLimits {
    /// Content, decoded-byte and parser ceilings, shared by the whole call.
    pub admission: AdmissionLimits,
    /// SQL result rows that a write may read, preflight rows included. The list of
    /// issues does not use it.
    pub sql_rows: u64,
    /// SQL result payload bytes that a write may read. The list of issues does not
    /// use it.
    pub sql_bytes: u64,
}

/// The validated record that one creation artifact carries.
#[derive(Clone, Debug, PartialEq)]
pub enum IssueRecord {
    /// A task, with all eleven model fields.
    Task(TaskValues),
    /// A project, with all four model fields.
    Project(ProjectValues),
    /// A Gest artifact entity, with all eight model fields. A source-registry entry is
    /// such an entity whose creation also holds the J card `gossil_declaration`.
    Artifact(ArtifactValues),
}

/// One stored issue ticket, as the writer stored it or the reader derived it again.
#[derive(Clone, Debug, PartialEq)]
pub struct IssueTicket {
    /// The forty lowercase hexadecimal bytes of the K card.
    pub ticket_id: String,
    /// The full SHA3-256 native name of the creation artifact.
    pub native_name: String,
    /// The task or project that the artifact carries.
    pub record: IssueRecord,
}

/// The fixed SQL of one Gest kind.
///
/// The `ticket` and `ticketchng` rows take one column for each J card, in card order,
/// which [`Creation::ticket_sql`] names. Only an artifact creation that re-emits to its
/// own bytes reaches it, so each name is a field of the kind.
struct KindSql {
    /// The typed table of the kind.
    table: &'static str,
    /// Insert the typed row from the values of [`KindSql::typed_fields`].
    typed: &'static str,
    /// Read the typed row of the kind in the combined scope whose `id` is `?1`, by its primary key.
    typed_one: &'static str,
    /// The J field of each typed column after `scope_key`, in table column order.
    typed_fields: &'static [&'static str],
}

/// The fixed SQL of the task kind.
const TASK: KindSql = KindSql {
    table: "g_gest_tasks",
    typed: "INSERT INTO g_gest_tasks(scope_key,id,project_id,title,priority,status,description,assigned_to,metadata,resolved_at,created_at,updated_at) VALUES('combined',?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
    typed_one: "SELECT scope_key,id,project_id,title,priority,status,description,assigned_to,metadata,resolved_at,created_at,updated_at FROM g_gest_tasks WHERE scope_key='combined' AND id=?1",
    typed_fields: &[
        "gest_id",
        "project_id",
        "title",
        "priority",
        "status",
        "description",
        "assigned_to",
        "metadata",
        "resolved_at",
        "created_at",
        "updated_at",
    ],
};

/// The fixed SQL of the project kind.
const PROJECT: KindSql = KindSql {
    table: "g_gest_projects",
    typed: "INSERT INTO g_gest_projects(scope_key,id,created_at,updated_at,archived_at) VALUES('combined',?1,?2,?3,?4)",
    typed_one: "SELECT scope_key,id,created_at,updated_at,archived_at FROM g_gest_projects WHERE scope_key='combined' AND id=?1",
    typed_fields: &["gest_id", "created_at", "updated_at", "archived_at"],
};

/// The fixed SQL of the artifact kind.
const ARTIFACT: KindSql = KindSql {
    table: "g_gest_artifacts",
    typed: "INSERT INTO g_gest_artifacts(scope_key,id,project_id,title,body,metadata,archived_at,created_at,updated_at) VALUES('combined',?1,?2,?3,?4,?5,?6,?7,?8)",
    typed_one: "SELECT scope_key,id,project_id,title,body,metadata,archived_at,created_at,updated_at FROM g_gest_artifacts WHERE scope_key='combined' AND id=?1",
    typed_fields: &[
        "gest_id",
        "project_id",
        "title",
        "body",
        "metadata",
        "archived_at",
        "created_at",
        "updated_at",
    ],
};

/// Every kind, in the order in which the proof of one issue reads their typed rows.
const KINDS: [&KindSql; 3] = [&TASK, &PROJECT, &ARTIFACT];

/// One creation artifact after it was parsed and emitted again with the same bytes.
pub(super) struct Creation {
    /// The fixed SQL of its kind.
    kind: &'static KindSql,
    /// The K card.
    pub(super) ticket_id: String,
    /// The decoded U card.
    pub(super) user: String,
    /// The native Julian day of the D card, as Fossil stores it.
    pub(super) mtime: Value,
    /// The D card.
    pub(super) date: NativeDate,
    /// Each J card name and decoded value, in card order.
    fields: Vec<(String, String)>,
    /// The validated record, after each change in [`Creation::changes`].
    pub(super) record: IssueRecord,
    /// The ticket changes that follow the creation, in the order of their D cards. Only
    /// the registry ticket of a native compartment has any (D4 of the compartment
    /// addressing amendment).
    pub(super) changes: Vec<Change>,
}

/// One ticket change of the registry ticket of a native compartment, after it was parsed
/// and emitted again with the same bytes.
///
/// `gos v compartment edit` writes it. It sets the J fields `gossil_paths` and
/// `updated_at`, and repeats `gossil_kind` and `gossil_schema` (GEST-01).
pub(super) struct Change {
    /// The RID of the artifact.
    pub(super) rid: i64,
    /// The full native name of the artifact.
    pub(super) hash: String,
    /// The receive record that the artifact owns.
    pub(super) receipt: i64,
    /// The decoded U card.
    user: String,
    /// The native Julian day of the D card, as Fossil stores it.
    mtime: Value,
    /// The D card.
    date: NativeDate,
    /// Each J card name and decoded value, in card order.
    fields: Vec<(String, String)>,
}

impl Creation {
    /// Return the value of one field after every change.
    /// # Arguments
    /// * `name` - The J field name.
    /// # Returns
    /// The decoded value of the newest card of that name, or `None` when no artifact of
    /// the ticket has one.
    fn field(&self, name: &str) -> Option<&str> {
        self.field_after(self.changes.len(), name)
    }

    /// Return the value of one field after the first `count` changes.
    /// # Arguments
    /// * `count` - How many changes apply, from 0 for the creation alone.
    /// * `name` - The J field name.
    /// # Returns
    /// The decoded value of the newest card of that name, or `None`.
    fn field_after(&self, count: usize, name: &str) -> Option<&str> {
        self.changes[..count]
            .iter()
            .rev()
            .map(|change| change.fields.as_slice())
            .chain(std::iter::once(self.fields.as_slice()))
            .find_map(|fields| {
                fields
                    .iter()
                    .find(|(field, _)| field == name)
                    .map(|(_, value)| value.as_str())
            })
    }

    /// Return the native date of the newest artifact of the ticket.
    /// # Returns
    /// The Julian day of the newest change, or of the creation.
    fn latest_mtime(&self) -> &Value {
        self.changes
            .last()
            .map_or(&self.mtime, |change| &change.mtime)
    }

    /// Return the D card of the newest artifact of the ticket.
    /// # Returns
    /// The D card of the newest change, or of the creation.
    pub(super) fn latest_date(&self) -> NativeDate {
        self.changes.last().map_or(self.date, |change| change.date)
    }

    /// Return the `comment` and `brief` of the native event of one change, as Fossil
    /// `manifest_ticket_event` writes them for a change that sets no status.
    ///
    /// Fossil reads the title and the status from the `ticket` row after the change, with
    /// the default settings `ticket-title-expr` and `ticket-status-column`. A NULL status
    /// reads as the empty text.
    /// # Arguments
    /// * `index` - The index of the change.
    /// # Returns
    /// The comment and the brief.
    fn change_event_text(&self, index: usize) -> (String, String) {
        let (long, short) = (&self.ticket_id[..16], &self.ticket_id[..10]);
        let title = htmlize(self.field_after(index + 1, "title").unwrap_or(""));
        let status = htmlize(self.field_after(index + 1, "status").unwrap_or(""));
        let count = self.changes[index].fields.len();
        let plural = if count == 1 { "" } else { "s" };
        (
            format!(
                "Ticket [{long}|{short}] <i>{title}</i> status still {status} with {count} other change{plural}"
            ),
            format!("Ticket [{long}|{short}]: {count} change{plural}"),
        )
    }

    /// Return the expected `event` and `tagxref` rows of one change.
    /// # Arguments
    /// * `index` - The index of the change.
    /// * `tagid` - The ID of the `tkt-K` tag.
    /// # Returns
    /// The `event` row and the `tagxref` row, in the column orders of
    /// [`AdmittedIssue`].
    fn change_rows(&self, index: usize, tagid: i64) -> (Vec<Value>, Vec<Value>) {
        let change = &self.changes[index];
        let (comment, brief) = self.change_event_text(index);
        native_issue_rows(
            change.rid,
            tagid,
            &change.mtime,
            &change.user,
            comment,
            brief,
        )
    }

    /// Apply one change that [`derive_change`] admitted.
    /// # Arguments
    /// * `change` - The change.
    /// * `record` - The record after the change.
    /// # Returns
    /// Success when the change comes after the newest artifact of the ticket.
    /// # Errors
    /// Refuses a change whose D card or native date does not follow those of the newest
    /// artifact, since Fossil replays a ticket in the order of the native dates.
    fn apply(&mut self, change: Change, record: IssueRecord) -> Result<(), StorageError> {
        let later = |held: &Value, next: &Value| matches!((julian_day(held), julian_day(next)), (Some(held), Some(next)) if next > held);
        if change.date <= self.latest_date() || !later(self.latest_mtime(), &change.mtime) {
            return Err(StorageError::state(DIFFERS));
        }
        self.changes.push(change);
        self.record = record;
        Ok(())
    }
    /// Return the values of the typed row, after `scope_key`, in column order.
    /// # Returns
    /// A JSON string as TEXT, a JSON number as INTEGER, a JSON null as NULL, and the
    /// metadata JSON text unchanged.
    fn typed_values(&self) -> Vec<Value> {
        self.kind
            .typed_fields
            .iter()
            .map(|name| {
                let raw = self.field(name).unwrap_or("null");
                match (*name, serde_json::from_str(raw)) {
                    ("metadata", _) => Value::Text(raw.into()),
                    (_, Ok(serde_json::Value::String(text))) => Value::Text(text),
                    (_, Ok(serde_json::Value::Number(number))) => {
                        number.as_i64().map_or(Value::Null, Value::Integer)
                    }
                    _ => Value::Null,
                }
            })
            .collect()
    }
    /// Return the SQL that inserts the `ticket` and the `ticketchng` row of the creation.
    ///
    /// The `ticket` statement binds the ticket ID as `?1`, the date as `?2` and each J
    /// value in card order from `?3`. The `ticketchng` statement binds the ticket ID as
    /// `?1`, the RID as `?2`, the date as `?3`, the actor as `?4` and each J value from `?5`.
    /// # Returns
    /// The `ticket` statement and the `ticketchng` statement.
    fn ticket_sql(&self) -> (String, String) {
        let names: Vec<String> = self
            .fields
            .iter()
            .map(|(name, _)| format!("\"{name}\""))
            .collect();
        let names = names.join(",");
        let from = |first: usize| {
            (first..first + self.fields.len())
                .map(|index| format!("?{index}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        (
            format!(
                "INSERT INTO ticket(tkt_uuid,tkt_mtime,tkt_ctime,{names}) VALUES(?1,?2,?2,{})",
                from(3)
            ),
            format!(
                "INSERT INTO ticketchng(tkt_id,tkt_rid,tkt_mtime,tkt_user,{names}) SELECT tkt_id,?2,?3,?4,{} FROM ticket WHERE tkt_uuid=?1",
                from(5)
            ),
        )
    }
    /// Return the payload hash that the J card `gossil_declaration` names, for a
    /// source-registry entry.
    /// # Returns
    /// The decoded JSON string, or `None` when the creation has no such card.
    pub(super) fn declaration(&self) -> Option<String> {
        self.field("gossil_declaration")
            .and_then(|raw| serde_json::from_str::<String>(raw).ok())
    }
    /// Return the Gest artifact of the ticket, after each change.
    /// # Returns
    /// The artifact, or `None` for a task or a project.
    pub(super) fn artifact(&self) -> Option<&crate::gest_artifact_values::ArtifactValues> {
        match &self.record {
            IssueRecord::Artifact(artifact) => Some(artifact),
            _ => None,
        }
    }
    /// Return the path patterns that the J card `gossil_paths` holds, for a registry entry
    /// that is a native compartment, after each change.
    /// # Returns
    /// The patterns, or `None` when the ticket has no such card. Only an artifact that
    /// re-emits to its own bytes reaches this method, so the value is a valid list.
    pub(super) fn paths(&self) -> Option<Vec<String>> {
        self.field("gossil_paths")
            .and_then(crate::compartment_paths::from_json)
    }
    /// Return the `comment` and `brief` of the native event, as Fossil `manifest_ticket_event` writes them for a new ticket.
    /// # Returns
    /// The comment with the HTML-escaped `title` column, which is empty for a project, and the brief.
    fn event_text(&self) -> (String, String) {
        let (long, short) = (&self.ticket_id[..16], &self.ticket_id[..10]);
        let title = htmlize(self.field_after(0, "title").unwrap_or(""));
        (
            format!("New ticket [{long}|{short}] <i>{title}</i>."),
            format!("New ticket [{long}|{short}]."),
        )
    }
}

/// Count the bytes that one value takes in a row.
///
/// A TEXT or BLOB value takes its own bytes. Any other value counts as 9 bytes, the
/// most that SQLite stores for a number.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// The bytes of the value.
fn value_bytes(value: &Value) -> usize {
    match value {
        Value::Text(text) => text.len(),
        Value::Blob(blob) => blob.len(),
        _ => 9,
    }
}

/// The most bytes that the values of one row of an issue may hold.
/// # Returns
/// [`crate::storage::EVENT_ROW_BYTES`], 999,998,976, or the smaller ceiling that a
/// unit test of this thread selected.
fn row_ceiling() -> usize {
    #[cfg(test)]
    if let Some(ceiling) = ROW_CEILING.with(std::cell::Cell::get) {
        return ceiling;
    }
    crate::storage::EVENT_ROW_BYTES
}
/// Make the issue writes of this thread use a smaller row ceiling, or clear that choice.
/// # Arguments
/// * `ceiling` - The most bytes of one row, or `None` for the real ceiling.
#[cfg(test)]
pub(crate) fn inject_row_ceiling(ceiling: Option<usize>) {
    ROW_CEILING.with(|selected| selected.set(ceiling));
}
#[cfg(test)]
thread_local! {
    /// The row ceiling that the current unit test selected.
    static ROW_CEILING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Refuse a creation whose `ticketchng`, `event` or typed row one SQLite row cannot hold.
///
/// The `ticket` row holds the same values as the `ticketchng` row, less its user and
/// receipt, so the `ticketchng` row stands for both. A longer value would be stored
/// as NULL with no error, as [`crate::storage::EVENT_ROW_BYTES`] explains,
/// so the writer runs this check before its first write.
///
/// For a task or a project, the check of the typed row never refuses before the check
/// of the `ticketchng` row. Each value of the typed row is the decoded JSON of a J
/// value, which the `ticketchng` row counts in full. The
/// check of the typed row stays, for a later kind whose typed row may hold more.
/// # Arguments
/// * `creation` - The admitted creation.
/// * `ceiling` - The most bytes of one row.
/// # Returns
/// Success when each row fits.
/// # Errors
/// Refuses the first row that is larger, with [`crate::storage::RowTooLarge`].
fn fits_rows(creation: &Creation, ceiling: usize) -> Result<(), StorageError> {
    let fields: usize = creation.fields.iter().map(|(_, value)| value.len()).sum();
    let (comment, brief) = creation.event_text();
    let mtime = value_bytes(&creation.mtime);
    let key = creation.ticket_id.len();
    let user = creation.user.len();
    let rows = [
        ("ticketchng", [key, 9, mtime, user, fields].iter().sum()),
        (
            "event",
            [mtime, 9, user, comment.len(), brief.len(), key + 4]
                .iter()
                .sum(),
        ),
        (
            creation.kind.table,
            creation
                .typed_values()
                .iter()
                .map(value_bytes)
                .sum::<usize>(),
        ),
    ];
    for (table, bytes) in rows {
        if bytes > ceiling {
            return Err(StorageError::row_too_large(crate::storage::RowTooLarge {
                table,
                bytes,
                ceiling,
            }));
        }
    }
    Ok(())
}

/// Refuse a ticket change whose `ticket`, `ticketchng` or `event` row is too large for one
/// SQLite row.
///
/// A longer value would be stored as NULL with no error, as
/// [`crate::storage::EVENT_ROW_BYTES`] explains, so [`WriteTransaction::store_change`]
/// runs this check before it writes a row.
/// # Arguments
/// * `rows` - Each table with the values of its new row.
/// * `ceiling` - The most bytes of one row.
/// # Returns
/// Success when each row fits.
/// # Errors
/// Refuses the first row that is larger, with [`crate::storage::RowTooLarge`].
fn fits_change(rows: &[(&'static str, &[Value])], ceiling: usize) -> Result<(), StorageError> {
    for (table, values) in rows {
        let bytes: usize = values.iter().map(value_bytes).sum();
        if bytes > ceiling {
            return Err(StorageError::row_too_large(crate::storage::RowTooLarge {
                table,
                bytes,
                ceiling,
            }));
        }
    }
    Ok(())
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

/// Parse one creation artifact and accept it only when its emitter writes the same bytes again.
/// # Arguments
/// * `tx` - The reserved transaction, which also supplies the native date of the D card.
/// * `bytes` - The complete artifact.
/// * `parse` - The call's parser ledger.
/// * `budget` - The call's content ledger.
/// # Returns
/// The kind, cards and validated record of the creation.
/// # Errors
/// Refuses a malformed artifact and every artifact that is not a complete canonical
/// task or project creation. A J value may hold `[`. The writer keeps it as written
/// and writes no `backlink` row for it, since backlinks are not ported.
pub(super) async fn derive_creation(
    tx: &mut WriteTransaction<'_>,
    bytes: &[u8],
    parse: &mut ParseWork,
    budget: &mut Budget,
) -> Result<Creation, StorageError> {
    let parsed = parse_recording_budgeted(tx, bytes, parse, budget).await?;
    if parsed.artifact_type() != ArtifactType::Ticket {
        return Err(StorageError::state(UNSUPPORTED));
    }
    let ticket_id = parsed.ticket_id().unwrap_or_default().to_vec();
    let actor = parsed
        .user()
        .map(|user| user.bytes.clone())
        .unwrap_or_default();
    let date = NativeDate::parse(parsed.date_token().unwrap_or_default())
        .map_err(|_| StorageError::state(UNSUPPORTED))?;
    let json = |name: &str| {
        raw_field(&parsed, name)
            .and_then(|v| serde_json::from_slice(v).ok())
            .unwrap_or(serde_json::Value::Null)
    };
    let (kind, record, emitted) = match raw_field(&parsed, "gossil_kind") {
        Some(b"task") => {
            let task = task_from_values(TaskValueInputs {
                gest_id: json("gest_id"),
                project_id: json("project_id"),
                title: json("title"),
                priority: json("priority"),
                status: json("status"),
                description: json("description"),
                assigned_to: json("assigned_to"),
                metadata: json("metadata"),
                resolved_at: json("resolved_at"),
                created_at: json("created_at"),
                updated_at: json("updated_at"),
            })
            .map_err(|_| StorageError::state(UNSUPPORTED))?;
            let emitted = crate::task_ticket::task_creation_bytes(
                &task,
                &ticket_id,
                &actor,
                date,
                bytes.len(),
            );
            (&TASK, IssueRecord::Task(task), emitted)
        }
        Some(b"project") => {
            let project = project_from_values(ProjectValueInputs {
                gest_id: json("gest_id"),
                archived_at: json("archived_at"),
                created_at: json("created_at"),
                updated_at: json("updated_at"),
            })
            .map_err(|_| StorageError::state(UNSUPPORTED))?;
            let emitted = crate::gest_ticket::project_creation_bytes(
                &project,
                &ticket_id,
                &actor,
                date,
                bytes.len(),
            );
            (&PROJECT, IssueRecord::Project(project), emitted)
        }
        Some(b"artifact") => {
            let artifact = artifact_from_values(ArtifactValueInputs {
                gest_id: json("gest_id"),
                project_id: json("project_id"),
                title: json("title"),
                body: json("body"),
                metadata: json("metadata"),
                archived_at: json("archived_at"),
                created_at: json("created_at"),
                updated_at: json("updated_at"),
            })
            .map_err(|_| StorageError::state(UNSUPPORTED))?;
            // Only an entity of the source registry holds `gossil_declaration`, and its
            // value is the JSON string of a payload hash (GEST-01, SRC-04). Only a native
            // compartment among them holds `gossil_paths`, the JSON array of its path
            // patterns (point t of the compartment addressing amendment).
            // A value of `gossil_paths` that does not decode to a valid list is `Some(None)`,
            // which no arm below emits.
            let paths = raw_field(&parsed, "gossil_paths").map(|raw| {
                std::str::from_utf8(raw)
                    .ok()
                    .and_then(crate::compartment_paths::from_json)
            });
            let declared =
                raw_field(&parsed, "gossil_declaration").map(|_| json("gossil_declaration"));
            let emitted = match (declared, paths) {
                (None, None) => crate::gest_ticket::artifact_creation_bytes(
                    &artifact,
                    &ticket_id,
                    &actor,
                    date,
                    bytes.len(),
                ),
                (Some(serde_json::Value::String(hash)), None) => {
                    crate::gest_ticket::registry_creation_bytes(
                        &artifact,
                        &hash,
                        &ticket_id,
                        &actor,
                        date,
                        bytes.len(),
                    )
                }
                (Some(serde_json::Value::String(hash)), Some(Some(paths))) => {
                    crate::gest_ticket::compartment_creation_bytes(
                        &artifact,
                        &hash,
                        &paths,
                        &ticket_id,
                        &actor,
                        date,
                        bytes.len(),
                    )
                }
                _ => return Err(StorageError::state(UNSUPPORTED)),
            };
            (&ARTIFACT, IssueRecord::Artifact(artifact), emitted)
        }
        _ => return Err(StorageError::state(UNSUPPORTED)),
    };
    let user = String::from_utf8(actor).map_err(|_| StorageError::state(UNSUPPORTED))?;
    if emitted.ok().as_deref() != Some(bytes) || user.contains('\0') {
        return Err(StorageError::state(UNSUPPORTED));
    }
    let fields = parsed
        .ticket_fields()
        .iter()
        .map(|field| {
            (
                String::from_utf8_lossy(field.name()).into_owned(),
                String::from_utf8_lossy(&field.value().bytes).into_owned(),
            )
        })
        .collect();
    Ok(Creation {
        kind,
        ticket_id: String::from_utf8_lossy(&ticket_id).into_owned(),
        user,
        mtime: super::native_stored_date(parsed.date().unwrap_or_default()),
        date,
        fields,
        record,
        changes: Vec::new(),
    })
}

/// The artifact of one ticket change before the replay applies it.
pub(super) struct Stored {
    /// The RID of the artifact.
    pub(super) rid: i64,
    /// Its full native name.
    pub(super) hash: String,
    /// Its receive record.
    pub(super) receipt: i64,
}

/// Parse one ticket change and accept it only when its emitter writes the same bytes
/// again, then apply it to the ticket.
///
/// This build reads two changes. One is the J patch that `gos v compartment edit` writes on
/// the registry ticket of a native compartment (D4 of the compartment addressing
/// amendment). It sets `gossil_paths` and `updated_at`. The other is the J patch that `gos
/// v change describe` writes on an artifact entity that is no registry entry, the entity of
/// a change (COMP-11). It sets `title`, `body` or both, and `updated_at`. Each repeats the
/// discriminators `gossil_kind` and `gossil_schema`. Its D card and its native date must
/// come after those of the newest artifact of the ticket.
/// # Arguments
/// * `tx` - The reserved transaction, which also supplies the native date of the D card.
/// * `bytes` - The complete artifact.
/// * `stored` - The RID, the name and the receipt of the artifact.
/// * `creation` - The ticket, with the changes before this one.
/// * `parse` - The call's parser ledger.
/// * `budget` - The call's content ledger.
/// # Returns
/// Success when the change applies.
/// # Errors
/// Refuses every other artifact, and a change of another ticket, of a ticket that is not an
/// artifact entity, or of a registry entry that is not a native compartment, with
/// [`UNSUPPORTED`], and a change out of order with [`DIFFERS`].
pub(super) async fn derive_change(
    tx: &mut WriteTransaction<'_>,
    bytes: &[u8],
    stored: Stored,
    creation: &mut Creation,
    parse: &mut ParseWork,
    budget: &mut Budget,
) -> Result<(), StorageError> {
    let unsupported = || StorageError::state(UNSUPPORTED);
    let parsed = parse_recording_budgeted(tx, bytes, parse, budget).await?;
    let artifact = creation.artifact().ok_or_else(unsupported)?;
    // A registry entry of a Git repository holds a declaration and no paths, and takes no
    // change.
    let compartment = creation.paths().is_some();
    let change = creation.paths().is_none() && creation.declaration().is_none();
    if parsed.artifact_type() != ArtifactType::Ticket
        || parsed.ticket_id() != Some(creation.ticket_id.as_bytes())
        || !(compartment || change)
    {
        return Err(unsupported());
    }
    let actor = parsed
        .user()
        .map(|user| user.bytes.clone())
        .unwrap_or_default();
    let date =
        NativeDate::parse(parsed.date_token().unwrap_or_default()).map_err(|_| unsupported())?;
    let json = |name: &str| {
        raw_field(&parsed, name)
            .and_then(|raw| serde_json::from_slice::<serde_json::Value>(raw).ok())
    };
    let updated = json("updated_at").ok_or_else(unsupported)?;
    let mut inputs = crate::gest_artifact_values::artifact_to_values(artifact);
    inputs.updated_at = updated;
    let emitted = if compartment {
        let paths = raw_field(&parsed, "gossil_paths")
            .and_then(|raw| std::str::from_utf8(raw).ok())
            .and_then(crate::compartment_paths::from_json)
            .ok_or_else(unsupported)?;
        let next = artifact_from_values(inputs).map_err(|_| unsupported())?;
        let emitted = crate::gest_ticket::compartment_paths_change_bytes(
            &next,
            &paths,
            creation.ticket_id.as_bytes(),
            &actor,
            date,
            bytes.len(),
        );
        (next, emitted)
    } else {
        let (title, body) = (json("title"), json("body"));
        let fields = crate::gest_ticket::DescriptionFields {
            title: title.is_some(),
            body: body.is_some(),
        };
        if let Some(title) = title {
            inputs.title = title;
        }
        if let Some(body) = body {
            inputs.body = body;
        }
        let next = artifact_from_values(inputs).map_err(|_| unsupported())?;
        let emitted = crate::gest_ticket::change_description_bytes(
            &next,
            fields,
            creation.ticket_id.as_bytes(),
            &actor,
            date,
            bytes.len(),
        );
        (next, emitted)
    };
    let (next, emitted) = emitted;
    let user = String::from_utf8(actor).map_err(|_| unsupported())?;
    if emitted.ok().as_deref() != Some(bytes) || user.contains('\0') {
        return Err(unsupported());
    }
    let fields = parsed
        .ticket_fields()
        .iter()
        .map(|field| {
            (
                String::from_utf8_lossy(field.name()).into_owned(),
                String::from_utf8_lossy(&field.value().bytes).into_owned(),
            )
        })
        .collect();
    let change = Change {
        rid: stored.rid,
        hash: stored.hash,
        receipt: stored.receipt,
        user,
        mtime: super::native_stored_date(parsed.date().unwrap_or_default()),
        date,
        fields,
    };
    creation.apply(change, IssueRecord::Artifact(next))
}

/// Find the decoded value of one J card of a parsed artifact.
/// # Arguments
/// * `parsed` - The parsed ticket.
/// * `name` - The J field name.
/// # Returns
/// The decoded bytes, or `None` when the artifact has no such card.
fn raw_field<'a>(parsed: &'a ParsedArtifact, name: &str) -> Option<&'a [u8]> {
    parsed
        .ticket_fields()
        .iter()
        .find(|field| field.name() == name.as_bytes())
        .map(|field| field.value().bytes.as_slice())
}

/// The steps of one write, after each of which a unit test can inject a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IssuePhase {
    /// The local receive record exists.
    Receipt,
    /// The private blob exists and names that receive record.
    Content,
    /// The `tkt-` tag and its `tagxref` row exist.
    Tag,
    /// The `ticket` and `ticketchng` rows exist.
    Ticket,
    /// The native event exists.
    Event,
    /// The typed row exists.
    Typed,
    /// The project binding and the checkout project rows exist.
    Binding,
    /// The checks of each command ran again on the new rows, and only COMMIT is left.
    Admission,
}

/// Mark the end of one write step. A unit test may make the step fail.
/// # Arguments
/// * `phase` - The step that just ended.
/// # Returns
/// Success, unless a unit test selected this step for a failure.
/// # Errors
/// Only a unit test can inject an error, which the transaction then rolls back.
fn issue_boundary(phase: IssuePhase) -> Result<(), StorageError> {
    #[cfg(test)]
    if ISSUE_FAILURE.with(|selected| selected.get() == Some(phase)) {
        return Err(StorageError::state("injected issue ticket failure"));
    }
    let _ = phase;
    Ok(())
}
/// Make the issue writes of this thread fail after one step, or clear that choice.
///
/// The unit tests of the `issue` commands use it for GEST-T08.
/// # Arguments
/// * `phase` - The step after which each write of this thread fails, or `None`.
#[cfg(test)]
pub(crate) fn inject_issue_failure(phase: Option<IssuePhase>) {
    ISSUE_FAILURE.with(|selected| selected.set(phase));
}
#[cfg(test)]
thread_local! {
    /// The step after which the current unit test makes the write fail.
    static ISSUE_FAILURE: std::cell::Cell<Option<IssuePhase>> = const { std::cell::Cell::new(None) };
}

/// The facts of one issue creation that the full proof keeps after it admits the issue.
pub(super) struct IssueFact {
    /// The RID of the creation artifact.
    pub(super) rid: i64,
    /// The receive record that the artifact owns.
    pub(super) receipt: i64,
    /// The full native name of the artifact.
    pub(super) hash: String,
    /// The name of the `tkt-K` tag.
    pub(super) tag: String,
    /// Whether the creation is an artifact entity, whose receipt its records may share.
    pub(super) artifact: bool,
}

/// The fields of the source registry that the creation of an artifact entity holds.
pub(super) struct RegistryFields {
    /// The payload hash that the J card `gossil_declaration` names, or `None`.
    pub(super) declaration: Option<String>,
    /// The path patterns that the J card `gossil_paths` holds, or `None`.
    pub(super) paths: Option<Vec<String>>,
}

/// The facts of one admitted artifact entity, which the carriers of its records target.
pub(super) struct ArtifactEntity {
    /// The RID of the creation artifact. A carrier on the entity follows it in RID order.
    pub(super) rid: i64,
    /// The Gest ID of the entity, which is the registry ID of a registry entry.
    pub(super) gest_id: String,
    /// The title of the entity, which is the name of its compartment.
    pub(super) title: String,
    /// The payload hash that the J card `gossil_declaration` names, for a registry entry.
    pub(super) declaration: Option<String>,
    /// The path patterns that the J card `gossil_paths` holds, for a native compartment.
    pub(super) paths: Option<Vec<String>>,
    /// The RID and the native name of each artifact of the ticket, the creation first.
    pub(super) artifacts: Vec<(i64, String)>,
    /// Whether the creation is public, which only a Git entry that `gos v source publish`
    /// published is.
    pub(super) public: bool,
}

/// The facts of the issues that the full proof keeps.
///
/// It keeps the facts of each issue and each record carrier, and the first difference
/// in the `event` and `tagxref` rows of an issue, which the proof reports when it
/// compares those tables.
pub(super) struct AdmittedIssues {
    /// The facts of each issue, in receipt order.
    pub(super) facts: Vec<IssueFact>,
    /// The first difference in the `event` or `tagxref` row of an issue.
    pub(super) rows: Option<StorageError>,
    /// The facts of each record carrier, in RID order.
    pub(super) records: Vec<super::change_store::RecordFact>,
    /// The RID, the native name and the receipt of each ticket change, which has one
    /// `event` row and one `tagxref` row of the tag of its ticket.
    pub(super) changes: Vec<(i64, String, i64)>,
    /// The RID of each artifact of a published Git entry, its creation, its payload and
    /// its carrier, sorted. Each is public, and each other artifact of an issue or a record
    /// is private.
    pub(super) published: Vec<i64>,
}

impl AdmittedIssues {
    /// Give the RID of every artifact that an issue or a record owns, which is each
    /// creation, each ticket change, each carrier and each payload.
    /// # Returns
    /// The RIDs, sorted and without duplicates.
    pub(super) fn owned_rids(&self) -> Vec<i64> {
        let mut rids: Vec<i64> = self
            .facts
            .iter()
            .map(|issue| issue.rid)
            .chain(self.changes.iter().map(|(rid, _, _)| *rid))
            .chain(
                self.records
                    .iter()
                    .flat_map(|record| [record.carrier_rid, record.payload_rid]),
            )
            .collect();
        rids.sort_unstable();
        rids.dedup();
        rids
    }

    /// Give the native name and the receipt of every artifact that an issue or a record owns.
    /// # Returns
    /// The name and the receipt of each RID of [`Self::owned_rids`].
    pub(super) fn named(&self) -> std::collections::BTreeMap<i64, (&str, i64)> {
        self.facts
            .iter()
            .map(|issue| (issue.rid, (issue.hash.as_str(), issue.receipt)))
            .chain(
                self.changes
                    .iter()
                    .map(|(rid, hash, receipt)| (*rid, (hash.as_str(), *receipt))),
            )
            .chain(self.records.iter().flat_map(|record| {
                [
                    (
                        record.carrier_rid,
                        (record.carrier_hash.as_str(), record.receipt),
                    ),
                    (
                        record.payload_rid,
                        (record.payload_hash.as_str(), record.payload_receipt),
                    ),
                ]
            }))
            .collect()
    }

    /// Give the receive record of each write of issues and records, once.
    ///
    /// One write of the private record store stores its entities, payloads and carriers
    /// under one receive record, so a receipt that an artifact entity or a record owns
    /// counts once. A task or a project has a receipt of its own, so its receipt counts
    /// each time, and so does the receipt of each ticket change. Two of them, or one of
    /// them and a record, may share a receipt. The check of the receipts refuses such a
    /// receipt, because it has a second owner.
    /// # Returns
    /// The receipts, in any order.
    pub(super) fn receipts(&self) -> Vec<i64> {
        let shared: BTreeSet<i64> = self
            .facts
            .iter()
            .filter(|issue| issue.artifact)
            .map(|issue| issue.receipt)
            .chain(
                self.records
                    .iter()
                    .flat_map(|record| [record.receipt, record.payload_receipt]),
            )
            .collect();
        self.facts
            .iter()
            .filter(|issue| !issue.artifact)
            .map(|issue| issue.receipt)
            .chain(self.changes.iter().map(|(_, _, receipt)| *receipt))
            .chain(shared)
            .collect()
    }
}

/// One admitted issue creation, with the native rows that its artifact gives.
///
/// The proof of one issue compares these rows.
pub(super) struct AdmittedIssue {
    /// The `event` row, in the column order type, mtime, objid, tagid, uid, bgcolor,
    /// euser, user, ecomment, comment, brief and omtime.
    pub(super) event: Vec<Value>,
    /// The `tagxref` row, in the column order tagid, tagtype, srcid, origid, value,
    /// mtime and rid.
    pub(super) tagxref: Vec<Value>,
    /// The ticket ID, the native name and the record that a replay of the artifact gives.
    pub(super) ticket: IssueTicket,
}

/// Give one expected row of `g_compartment` of an implicit compartment, in column order.
/// # Arguments
/// * `id` - The compartment ID.
/// * `name` - Its fixed name.
/// * `role` - Its role.
/// * `store` - Its store.
/// * `backend` - Its code backend, or NULL.
/// # Returns
/// The row, with the combined scope key and no registry facts.
fn compartment_row(id: &str, name: &str, role: &str, store: &str, backend: Value) -> Vec<Value> {
    vec![
        Value::Text("combined".into()),
        Value::Text(id.into()),
        Value::Text(name.into()),
        Value::Text(role.into()),
        Value::Text(store.into()),
        backend,
        Value::Null,
        Value::Null,
        Value::Null,
    ]
}

/// Give the ID of each tag above the 12 built-in tags, in the order of the receipts that created them.
///
/// Each first check-in of a new branch creates its `sym-NAME` tag, each first use of a
/// tag creates its `sym-NAME` tag, and each issue creates its `tkt-K` tag. Each takes
/// the next free ID, so the IDs follow the receipt order.
///
/// Within one receipt the order key orders them, from the smallest, then the rank, and
/// then the name. The order key is the RID for a check-in, a wiki page or a control artifact that
/// stock Fossil may have written. A push usually makes its tags in the order of the RIDs,
/// and the proof accepts any order of them within one receipt. The order key is minus the
/// RID for a private check-in of Gossil, and 0 for a control artifact of Gossil. One
/// commit can write a public S and the private C of a compartment, and its tags take
/// their IDs in RID order. The rank is 0 for the name of a branch or of a control
/// artifact, 1 for a tag of an S or a W, and 4 for an issue, which comes last.
/// # Arguments
/// * `issues` - Every admitted issue.
/// * `names` - The receipt, the order key, the rank and the `sym-NAME` or `wiki-TITLE`
///   tag of each first check-in of a branch, private or shared, of each tag of a
///   check-in or a control artifact, and of each wiki page.
/// # Returns
/// Each expected `(tagid, tagname)` row in ID order, and for each row the receipt of a
/// tag that stock Fossil may have made, or `None`. Fossil numbers the tags of one pull
/// in the order that it crosslinks the artifacts, and the rows do not record that
/// order. So the tags of stock Fossil within one receipt may hold their IDs in any
/// order.
pub(super) fn assign_tags(
    issues: &[IssueFact],
    names: &[(i64, i64, u8, String)],
) -> (Vec<Vec<Value>>, Vec<Option<i64>>) {
    // An issue never shares a receipt with a check-in.
    let mut created: Vec<(i64, i64, u8, &str)> = issues
        .iter()
        .map(|issue| (issue.receipt, 0, 4, issue.tag.as_str()))
        .chain(
            names
                .iter()
                .map(|(receipt, order, rank, name)| (*receipt, *order, *rank, name.as_str())),
        )
        .collect();
    created.sort_unstable_by_key(|(receipt, order, rank, name)| {
        (*receipt, *rank == 4, order.unsigned_abs(), *rank, *name)
    });
    // A name that many first W of private branches share gets its tag at the first.
    let mut made = std::collections::BTreeSet::new();
    created.retain(|(_, _, _, name)| made.insert(*name));
    let groups = created
        .iter()
        .map(|(receipt, order, _, _)| (*order > 0).then_some(*receipt))
        .collect();
    let rows = created
        .into_iter()
        .zip(13..)
        .map(|((_, _, _, name), id)| vec![Value::Integer(id), Value::Text(name.into())])
        .collect();
    (rows, groups)
}

impl WriteTransaction<'_> {
    /// Check that a new creation may be stored. Each of its rows must fit one SQLite row,
    /// through `fits_rows`. No row may hold its ticket ID, tag, artifact or Gest ID, and
    /// the project of a task or an artifact must be held and not archived.
    ///
    /// Each lookup uses an index or a primary key.
    /// # Arguments
    /// * `creation` - The admitted creation.
    /// * `name` - The native name of its artifact.
    /// * `budget` - The call's content ledger.
    /// * `sql` - The call's SQL ledger.
    /// # Returns
    /// Success when the creation is new and its project is open.
    /// # Errors
    /// Refuses a row over the row ceiling with [`crate::storage::RowTooLarge`], a held
    /// identity with [`UNSUPPORTED`], a missing or archived project with
    /// [`TASK_PROJECT`], exhausted ceilings and SQL failures.
    pub(super) async fn preflight_creation(
        &mut self,
        creation: &Creation,
        name: &str,
        budget: &mut Budget,
        sql: &mut SqlWork,
    ) -> Result<(), StorageError> {
        fits_rows(creation, row_ceiling())?;
        let tag = format!("tkt-{}", creation.ticket_id);
        let gest_id = creation.typed_values().remove(0);
        let held = self
            .query_bound_work(
                HELD,
                vec![
                    Value::Text(creation.ticket_id.clone()),
                    Value::Text(tag),
                    Value::Text(name.into()),
                    gest_id,
                ],
                1,
                sql,
                budget,
            )
            .await?;
        if held != vec![vec![Value::Integer(0)]] {
            return Err(StorageError::state(UNSUPPORTED));
        }
        if !matches!(creation.record, IssueRecord::Project(_)) {
            let project = creation.typed_values().remove(1);
            let open = self
                .query_bound_work(OPEN_PROJECT, vec![project], 1, sql, budget)
                .await?;
            if open != vec![vec![Value::Integer(1)]] {
                return Err(StorageError::state(TASK_PROJECT));
            }
        }
        Ok(())
    }

    /// Write the native and typed rows of one creation, under the newest receive record.
    ///
    /// The caller wrote that receive record, and ran [`Self::preflight_creation`]. The
    /// call writes the private blob, the `tkt-K` tag and its `tagxref` row, the `ticket`
    /// and `ticketchng` rows, the `event` row and the typed row, as stock Fossil 2.29
    /// writes them when it receives the artifact as a private artifact. A project also
    /// gets the `g_compartment` row of its `issues` compartment.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `bytes` - The complete creation artifact.
    /// * `creation` - The admitted creation of `bytes`.
    /// * `name` - The native name of `bytes`.
    /// * `budget` - The call's content ledger.
    /// * `sql` - The call's SQL ledger.
    /// # Returns
    /// The RID of the stored artifact.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures, and an injected failure in a unit test.
    pub(super) async fn store_creation(
        &mut self,
        principal: &Principal,
        bytes: &[u8],
        creation: &Creation,
        name: &str,
        budget: &mut Budget,
        sql: &mut SqlWork,
    ) -> Result<i64, StorageError> {
        let tag = format!("tkt-{}", creation.ticket_id);
        let k = || Value::Text(creation.ticket_id.clone());
        let rid = self
            .put_private_file_content_budget_with_sql(principal, name, bytes, budget, sql)
            .await?;
        self.execute_bound(
            "UPDATE blob SET rcvid=(SELECT max(rcvid) FROM rcvfrom) WHERE rid=?1",
            vec![Value::Integer(rid)],
        )
        .await?;
        issue_boundary(IssuePhase::Content)?;
        self.execute_bound(
            "INSERT INTO tag(tagname) VALUES(?1)",
            vec![Value::Text(tag.clone())],
        )
        .await?;
        self.execute_bound("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT tagid,1,?1,?1,NULL,?2,?1 FROM tag WHERE tagname=?3", vec![Value::Integer(rid), creation.mtime.clone(), Value::Text(tag.clone())]).await?;
        issue_boundary(IssuePhase::Tag)?;
        let values = creation
            .fields
            .iter()
            .map(|(_, value)| Value::Text(value.clone()));
        let (ticket, change) = creation.ticket_sql();
        // The column names are the fixed field names of the kind, so the SQL
        // holds no caller text.
        self.query_bound(
            &ticket,
            [k(), creation.mtime.clone()]
                .into_iter()
                .chain(values.clone())
                .collect(),
        )
        .await?;
        // The column names are the fixed field names of the kind, so the SQL
        // holds no caller text.
        self.query_bound(
            &change,
            [
                k(),
                Value::Integer(rid),
                creation.mtime.clone(),
                Value::Text(creation.user.clone()),
            ]
            .into_iter()
            .chain(values)
            .collect(),
        )
        .await?;
        issue_boundary(IssuePhase::Ticket)?;
        let (comment, brief) = creation.event_text();
        self.execute_bound("REPLACE INTO event(type,tagid,mtime,objid,user,comment,brief) SELECT 't',tagid,?1,?2,?3,?4,?5 FROM tag WHERE tagname=?6", vec![creation.mtime.clone(), Value::Integer(rid), Value::Text(creation.user.clone()), Value::Text(comment), Value::Text(brief), Value::Text(tag)]).await?;
        issue_boundary(IssuePhase::Event)?;
        self.execute_bound(creation.kind.typed, creation.typed_values())
            .await?;
        if let IssueRecord::Project(_) = creation.record {
            self.execute_bound(ISSUES_COMPARTMENT, vec![creation.typed_values().remove(0)])
                .await?;
        }
        Ok(rid)
    }

    /// Write one ticket change of a proven ticket, with the rows that its replay gives,
    /// under the newest receive record.
    ///
    /// The caller wrote that receive record. The call stores the artifact as private
    /// content, with its row of the private ledger, and writes its `tagxref` and `event`
    /// rows and its `ticketchng` row. It writes the `ticket` row and the typed row again
    /// with the values after the change, as Fossil's `ticket_rebuild_entry` would. Every
    /// row comes from the replay of the proof, so the writer and the proof hold one rule.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `creation` - The proven ticket, which takes the change.
    /// * `origin` - The RID of the creation artifact, and the ID of the `tkt-K` tag.
    /// * `bytes` - The complete change artifact.
    /// * `budget` - The call's content ledger.
    /// * `sql` - The call's SQL ledger.
    /// * `parse` - The call's parser ledger.
    /// # Returns
    /// The RID of the stored artifact.
    /// # Errors
    /// Refuses a change that [`derive_change`] refuses, exhausted ceilings and SQL
    /// failures.
    #[allow(
        clippy::too_many_arguments,
        reason = "the write of one change reads the ticket, its tag and three ledgers"
    )]
    pub(super) async fn store_change(
        &mut self,
        principal: &Principal,
        creation: &mut Creation,
        origin: (i64, i64),
        bytes: &[u8],
        budget: &mut Budget,
        sql: &mut SqlWork,
        parse: &mut ParseWork,
    ) -> Result<i64, StorageError> {
        let (creation_rid, tagid) = origin;
        let name = native_name(bytes, budget)?;
        let rid = self
            .put_private_file_content_budget_with_sql(principal, &name, bytes, budget, sql)
            .await?;
        self.execute_bound(
            "UPDATE blob SET rcvid=(SELECT max(rcvid) FROM rcvfrom) WHERE rid=?1",
            vec![Value::Integer(rid)],
        )
        .await?;
        let receipt = bounded_scalar(
            self,
            "SELECT rcvid FROM blob WHERE rid=?1",
            vec![Value::Integer(rid)],
            budget,
        )
        .await?;
        let stored = Stored {
            rid,
            hash: name,
            receipt,
        };
        derive_change(self, bytes, stored, creation, parse, budget).await?;
        let (event, tagxref) = creation.change_rows(creation.changes.len() - 1, tagid);
        let ticket_columns = column_names(self, "ticket", budget).await?;
        let change_columns = column_names(self, "ticketchng", budget).await?;
        let tkt_id = Value::Integer(
            bounded_scalar(
                self,
                "SELECT tkt_id FROM ticket WHERE tkt_uuid=?1",
                vec![Value::Text(creation.ticket_id.clone())],
                budget,
            )
            .await?,
        );
        let (ticket, mut changes) = native_rows(
            &ticket_columns,
            &change_columns,
            creation,
            creation_rid,
            &tkt_id,
        );
        // The new `ticketchng` row is the last one, as below.
        let change_row = changes.last().map_or(&[][..], Vec::as_slice);
        fits_change(
            &[
                ("ticket", &ticket),
                ("ticketchng", change_row),
                ("event", &event),
            ],
            row_ceiling(),
        )?;
        self.execute_bound("INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(?1,?2,?3,?4,?5,?6,?7)", tagxref).await?;
        self.execute_bound("INSERT INTO event(type,mtime,objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief,omtime) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)", event).await?;
        let quoted = |name: &String| format!("\"{}\"", name.replace('"', "\"\""));
        // The column names come from the schema that admission checked, so the SQL holds
        // no caller text.
        let set: Vec<String> = ticket_columns
            .iter()
            .enumerate()
            .map(|(at, name)| format!("{}=?{}", quoted(name), at + 1))
            .collect();
        let mut values = ticket;
        values.push(tkt_id);
        let update = format!(
            "UPDATE ticket SET {} WHERE tkt_id=?{}",
            set.join(","),
            values.len()
        );
        self.query_bound(&update, values).await?;
        // The rows are in RID order, and the new artifact has the highest RID.
        let row = changes.pop().unwrap_or_default();
        let names: Vec<String> = change_columns.iter().map(quoted).collect();
        let marks: Vec<String> = (1..=names.len()).map(|at| format!("?{at}")).collect();
        let insert = format!(
            "INSERT INTO ticketchng({}) VALUES({})",
            names.join(","),
            marks.join(",")
        );
        self.query_bound(&insert, row).await?;
        let gest_id = creation.typed_values().remove(0);
        let delete = format!(
            "DELETE FROM {} WHERE scope_key='combined' AND id=?1",
            creation.kind.table
        );
        self.query_bound(&delete, vec![gest_id]).await?;
        self.execute_bound(creation.kind.typed, creation.typed_values())
            .await?;
        Ok(rid)
    }

    /// Admit every private issue creation that the repository holds, with each row it gives.
    ///
    /// Each `tkt-` tag names one artifact, which must be one canonical task or project
    /// creation. The `ticket`, `ticketchng`, `g_gest_tasks` and `g_gest_projects` tables
    /// must equal what replay of those artifacts gives, row for row. No ticket ID or
    /// Gest ID may appear twice, across both kinds.
    ///
    /// The issues are read in pages of 256, in receipt order, and each one is replayed
    /// and compared by its keys, then dropped. The count of each table must then be the
    /// count of the issues. So the memory of the proof follows the largest issue, and
    /// it keeps only a few facts of each one. A difference in the rows of an issue waits
    /// until each artifact is admitted. A difference in its `event` and `tagxref` rows
    /// waits for the caller, which reports it where it compares those tables.
    /// # Arguments
    /// * `principal` - The authenticated owner, who may read private content.
    /// * `limits` - The admission ceilings. The parser entry ceiling bounds the issues.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The facts of each admitted issue, in receipt order, and the first difference in
    /// its `event` and `tagxref` rows.
    /// # Errors
    /// Refuses an artifact that is not a canonical creation, a row that differs from
    /// replay, a repeated ticket or Gest ID, exhausted ceilings and SQL failures.
    pub(super) async fn admit_issues(
        &mut self,
        principal: &Principal,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<AdmittedIssues, StorageError> {
        let (n, width) = (limits.parser.entries, limits.parser.input_bytes);
        let row_bytes = proof_row_bytes(limits);
        let total = bounded_scalar(self, "SELECT count(*) FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname GLOB 'tkt-*'", vec![], work).await?;
        within_count(total, n)?;
        let ticket_columns = column_names(self, "ticket", work).await?;
        let change_columns = column_names(self, "ticketchng", work).await?;
        let mut facts = Vec::new();
        // The unique tag names and ticket IDs keep each K once, and the stored ticket
        // rows must match. The typed tables cannot show a Gest ID that two artifacts share.
        let mut gest_ids = BTreeSet::new();
        // The first difference in the ticket and typed rows, which comes after every
        // artifact is admitted, and the first in the `event` and `tagxref` rows.
        let (mut tables, mut rows) = (None, None);
        let (mut tasks, mut projects) = (0_i64, 0_i64);
        let mut project_ids = Vec::new();
        // The artifact entities, by their K, for the carriers that target them, and the
        // Gest ID and the artifacts of each task, by its K, for the links that name it.
        let mut entities = std::collections::BTreeMap::new();
        let mut task_tickets = std::collections::BTreeMap::new();
        // The ticket changes that the replay of a creation read, which a later page skips,
        // and the facts of each change.
        let mut replayed = BTreeSet::new();
        let mut changes = Vec::new();
        let mut after = (i64::MIN, i64::MIN, i64::MIN);
        loop {
            work.charge_decoded(256 * 512 + 512)?;
            let page = self.query_bound("SELECT x.rid,b.uuid,b.rcvid,t.tagid,t.tagname FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname GLOB 'tkt-*' AND (b.rcvid,x.rid,t.tagid)>(?1,?2,?3) ORDER BY b.rcvid,x.rid,t.tagid LIMIT 256", vec![Value::Integer(after.0), Value::Integer(after.1), Value::Integer(after.2)]).await?;
            validate_retained_rows(&page, page.len(), width)?;
            charge_retained_text(&page, work)?;
            if page.is_empty() {
                break;
            }
            for row in &page {
                let (rid, hash, receipt, tagid, tag) = issue_row(row)?;
                after = (*receipt, *rid, *tagid);
                // The replay of its creation read each ticket change already.
                if replayed.remove(rid) {
                    continue;
                }
                let (_, _, bytes) = self.recorded_content(principal, hash, work).await?;
                let mut creation = derive_creation(self, &bytes, parse, work).await?;
                drop(bytes);
                self.replay_changes(principal, &mut creation, *tagid, *rid, n, work, parse)
                    .await?;
                for change in &creation.changes {
                    replayed.insert(change.rid);
                    changes.push((change.rid, change.hash.clone(), change.receipt));
                }
                let gest_id = creation.field("gest_id").unwrap_or_default();
                if *tag != format!("tkt-{}", creation.ticket_id)
                    || !gest_ids.insert(gest_id.to_owned())
                {
                    return Err(StorageError::state(DIFFERS));
                }
                let artifacts: Vec<(i64, String)> = std::iter::once((*rid, hash.clone()))
                    .chain(
                        creation
                            .changes
                            .iter()
                            .map(|change| (change.rid, change.hash.clone())),
                    )
                    .collect();
                match &creation.record {
                    IssueRecord::Task(task) => {
                        tasks += 1;
                        task_tickets.insert(
                            creation.ticket_id.clone(),
                            super::change_store::TaskFacts {
                                key: task.gest_id.to_string(),
                                project: task.project_id.to_string(),
                                artifacts,
                            },
                        );
                    }
                    IssueRecord::Project(_) => {
                        projects += 1;
                        // The first typed value of a project is its Gest ID, as text.
                        project_ids.extend(creation.typed_values().remove(0).as_text().cloned());
                    }
                    IssueRecord::Artifact(artifact) => {
                        let public = bounded_scalar(
                            self,
                            "SELECT NOT EXISTS(SELECT 1 FROM private WHERE rid=?1)",
                            vec![Value::Integer(*rid)],
                            work,
                        )
                        .await?
                            == 1;
                        let entity = ArtifactEntity {
                            rid: *rid,
                            gest_id: artifact.gest_id.to_string(),
                            title: artifact.title.clone(),
                            declaration: creation.declaration(),
                            paths: creation.paths(),
                            artifacts,
                            public,
                        };
                        entities.insert(creation.ticket_id.clone(), entity);
                    }
                }
                if tables.is_none() {
                    let result = self
                        .issue_tables(
                            &ticket_columns,
                            &change_columns,
                            &creation,
                            *rid,
                            row_bytes,
                            work,
                        )
                        .await;
                    tables = self.deferred(result, DIFFERS)?;
                }
                if rows.is_none() {
                    let result = self
                        .issue_events(&creation, *rid, hash, *tagid, row_bytes, work)
                        .await;
                    rows = self.deferred(result, "recording native projection differs")?;
                }
                facts.push(IssueFact {
                    rid: *rid,
                    receipt: *receipt,
                    hash: hash.clone(),
                    tag: tag.clone(),
                    artifact: matches!(creation.record, IssueRecord::Artifact(_)),
                });
            }
        }
        // A row that the page skips, such as one without an integer receipt, is foreign.
        if facts.len().saturating_add(changes.len()) as i64 != total || !replayed.is_empty() {
            return Err(StorageError::state(DIFFERS));
        }
        if let Some(error) = tables {
            return Err(error);
        }
        let issues = facts.len() as i64;
        for (sql, expected) in [
            ("SELECT count(*) FROM ticket NOT INDEXED", issues),
            (
                "SELECT count(*) FROM ticketchng NOT INDEXED",
                issues.saturating_add(changes.len() as i64),
            ),
            ("SELECT count(*) FROM g_gest_tasks NOT INDEXED", tasks),
            ("SELECT count(*) FROM g_gest_projects NOT INDEXED", projects),
        ] {
            if bounded_scalar(self, sql, vec![], work).await? != expected {
                return Err(StorageError::state(DIFFERS));
            }
            work.count_comparison();
        }
        // The comparisons of the record store keep the count of the summary of verify,
        // which the guides print.
        let artifacts = bounded_scalar(
            self,
            "SELECT count(*) FROM g_gest_artifacts NOT INDEXED",
            vec![],
            work,
        )
        .await?;
        if artifacts != entities.len() as i64 {
            return Err(StorageError::state(DIFFERS));
        }
        // The carriers of the records, after every entity that they may target.
        let records = self
            .admit_records(principal, limits, &entities, &task_tickets, work, parse)
            .await?;
        self.admit_compartments(
            &principal.repository,
            &project_ids,
            &records.compartments,
            &records.published,
            row_bytes,
            work,
        )
        .await?;
        let git: BTreeSet<String> = records
            .compartments
            .iter()
            .filter(|row| row.get(5) == Some(&Value::Text("git".into())))
            .filter_map(|row| row.get(1).and_then(Value::as_text).cloned())
            .collect();
        self.admit_locations(principal, &git, row_bytes, work)
            .await?;
        self.admit_current_changes(principal, &records.changes, row_bytes, work)
            .await?;
        Ok(AdmittedIssues {
            facts,
            rows,
            records: records.facts,
            changes,
            published: records.published_rids,
        })
    }

    /// Admit the rows of `g_compartment`, which are the implicit `main` of the host, the
    /// implicit `issues` of each admitted project (CMP-T01), and the row of each
    /// declared registry entry (SRC-07).
    /// # Arguments
    /// * `host` - The repository ID of the host, which the proof checked against
    ///   `g_storage` first.
    /// * `projects` - The Gest ID of each admitted project.
    /// * `registry` - The expected row of each declared registry entry, in column order.
    /// * `published` - The registry ID of each published Git entry.
    /// * `row_bytes` - The ceiling of the bytes of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success when the table holds exactly the expected rows.
    /// # Errors
    /// Refuses any other row with `stored compartment rows differ from the repository`,
    /// exhausted ceilings and SQL failures.
    async fn admit_compartments(
        &mut self,
        host: &str,
        projects: &[String],
        registry: &[Vec<Value>],
        published: &BTreeSet<String>,
        row_bytes: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let main = compartment_row(host, "main", "code", "native", Value::Text("native".into()));
        let mut expected: Vec<Vec<Value>> = projects
            .iter()
            .map(|id| compartment_row(id, "issues", "issues", "gest", Value::Null))
            .chain(std::iter::once(main))
            .chain(registry.iter().cloned())
            .collect();
        expected.sort_by(|a, b| a[1].as_text().cmp(&b[1].as_text()));
        let limit = expected.len().saturating_add(1);
        let held = bounded_rows(self, COMPARTMENT_ROWS, vec![], limit, row_bytes, work).await?;
        if held != expected {
            return Err(StorageError::state(
                "stored compartment rows differ from the repository",
            ));
        }
        super::change_store::check_labels(
            registry
                .iter()
                .filter_map(|row| row.get(2).and_then(Value::as_text))
                .map(String::as_str),
        )?;
        // D3 and point s: the config row of each compartment, and one owner of each pattern.
        self.check_compartment_config(&expected, published, work)
            .await?;
        self.refuse_equal_patterns(work).await
    }

    /// Say whether the `ticket`, `ticketchng` and typed rows of one issue are the rows
    /// that its creation gives.
    ///
    /// The `ticket` row is found by its ticket ID, which is unique. Its `tkt_id` is a
    /// local key that the artifact does not hold: Gossil gives the next free one, and
    /// Fossil's `ticket_rebuild`, which `fossil configuration pull ticket` runs, numbers
    /// the tickets again in the order of their names. So any `tkt_id` is admitted, and
    /// the one `ticketchng` row of the issue must name it. The counts of both tables,
    /// which the caller compares with the count of issues, then leave no other row.
    /// # Arguments
    /// * `ticket_columns` - The `ticket` column names, in column order.
    /// * `change_columns` - The `ticketchng` column names, in column order.
    /// * `creation` - The derived creation.
    /// * `rid` - The RID of the artifact.
    /// * `row_bytes` - The ceiling of the bytes of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// True when each row matches.
    /// # Errors
    /// Refuses a key with more rows than its ceiling, a row over `row_bytes`, exhausted
    /// work and SQL failures.
    async fn issue_tables(
        &mut self,
        ticket_columns: &[String],
        change_columns: &[String],
        creation: &Creation,
        rid: i64,
        row_bytes: usize,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        let held = bounded_rows(
            self,
            "SELECT * FROM ticket WHERE tkt_uuid=?1",
            vec![Value::Text(creation.ticket_id.clone())],
            2,
            row_bytes,
            work,
        )
        .await?;
        let Some(tkt_id) = ticket_key(ticket_columns, &held) else {
            return Ok(false);
        };
        let (ticket, changes) = native_rows(ticket_columns, change_columns, creation, rid, &tkt_id);
        if held != [ticket] {
            return Ok(false);
        }
        let held = bounded_rows(
            self,
            "SELECT * FROM ticketchng WHERE tkt_id=?1 ORDER BY tkt_rid",
            vec![tkt_id],
            changes.len().saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        if held != changes {
            return Ok(false);
        }
        let gest_id = creation.typed_values().remove(0);
        let held = bounded_rows(
            self,
            creation.kind.typed_one,
            vec![gest_id],
            2,
            row_bytes,
            work,
        )
        .await?;
        Ok(held == [typed_row(creation)])
    }

    /// Say whether the `event` and `tagxref` rows of a creation and of each of its changes
    /// are the rows that the replay gives.
    /// # Arguments
    /// * `creation` - The derived creation, with its changes.
    /// * `rid` - The RID of the creation artifact.
    /// * `hash` - Its native name.
    /// * `tagid` - The ID of the `tkt-K` tag.
    /// * `row_bytes` - The ceiling of the bytes of one row.
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// True when each row matches.
    /// # Errors
    /// Refuses a key with more rows than its ceiling, a row over `row_bytes`, exhausted
    /// work and SQL failures.
    async fn issue_events(
        &mut self,
        creation: &Creation,
        rid: i64,
        hash: &str,
        tagid: i64,
        row_bytes: usize,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        let issue = admitted(rid, hash, tagid, creation);
        let expected = std::iter::once((rid, issue.event, issue.tagxref)).chain(
            (0..creation.changes.len()).map(|index| {
                let (event, tagxref) = creation.change_rows(index, tagid);
                (creation.changes[index].rid, event, tagxref)
            }),
        );
        for (rid, expected_event, expected_tagxref) in expected.collect::<Vec<_>>() {
            let event = bounded_rows(self, "SELECT type,mtime,objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief,omtime FROM event WHERE objid=?1", vec![Value::Integer(rid)], 2, row_bytes, work).await?;
            let tagxref = bounded_rows(self, "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref WHERE rid=?1 ORDER BY tagid", vec![Value::Integer(rid)], 2, row_bytes, work).await?;
            let same_event =
                matches!(event.as_slice(), [event] if event_matches(event, &expected_event));
            if !same_event || tagxref != [expected_tagxref] {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Read each ticket change of one ticket after its creation, in the order of the native
    /// dates, and apply it through [`derive_change`].
    /// # Arguments
    /// * `principal` - The authenticated owner, who may read private content.
    /// * `creation` - The derived creation, which takes the changes.
    /// * `tagid` - The ID of the `tkt-K` tag.
    /// * `rid` - The RID of the creation artifact.
    /// * `entries` - The most changes that the call reads.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// Success when each change applies.
    /// # Errors
    /// Refuses a `tagxref` row whose blob differs from the stored content, the refusals of
    /// [`derive_change`], exhausted ceilings and SQL failures.
    #[allow(
        clippy::too_many_arguments,
        reason = "the replay of one ticket reads its tag, its creation and both ledgers"
    )]
    pub(super) async fn replay_changes(
        &mut self,
        principal: &Principal,
        creation: &mut Creation,
        tagid: i64,
        rid: i64,
        entries: usize,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(), StorageError> {
        let rows = bounded_rows(self, "SELECT b.uuid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=?1 AND x.rid<>?2 ORDER BY x.mtime,x.rid", vec![Value::Integer(tagid), Value::Integer(rid)], entries.max(1), 256, work).await?;
        for row in rows {
            let hash = super::compartment_branch::text_cell(&row)?;
            // The content read gives the RID and the receive record of the blob.
            let (rid, receipt, bytes) = self.recorded_content(principal, &hash, work).await?;
            let stored = Stored { rid, hash, receipt };
            derive_change(self, &bytes, stored, creation, parse, work).await?;
        }
        Ok(())
    }

    /// Keep the first difference of an issue until the proof reaches its comparison.
    ///
    /// A provider failure latches the transaction, so it fails at once.
    /// # Arguments
    /// * `result` - True when the rows match, or the refusal of the read.
    /// * `message` - The refusal of rows that differ.
    /// # Returns
    /// The difference, or `None` when the rows match.
    /// # Errors
    /// Refuses a latched provider failure.
    fn deferred(
        &self,
        result: Result<bool, StorageError>,
        message: &str,
    ) -> Result<Option<StorageError>, StorageError> {
        settle_difference(self.failure.is_some(), result, message)
    }

    /// Bind a registered checkout with no project to the one live project, as `issue init`
    /// in a second checkout and `gos v fork` do.
    ///
    /// It writes no ticket, only the `g_project_binding` row with the root of the checkout
    /// and the `g_checkout_project` row, and then admits the binding. A checkout that is
    /// bound keeps its project. With no live project, or more than one, it writes nothing.
    /// # Arguments
    /// * `checkout_id` - The ID of the registered checkout.
    /// * `budget` - The operation's content ledger.
    /// # Returns
    /// The Gest ID of the project of the checkout, or `None` when it has none.
    /// # Errors
    /// Refuses a binding that admission refuses, exhausted ceilings and SQL failures.
    pub(super) async fn bind_one_live_project(
        &mut self,
        checkout_id: &str,
        budget: &mut Budget,
    ) -> Result<Option<String>, StorageError> {
        let bound = bounded_rows(
            self,
            "SELECT project_id FROM g_checkout_project WHERE checkout_id=?1",
            vec![Value::Text(checkout_id.into())],
            1,
            128,
            budget,
        )
        .await?;
        if let Some(project) = bound.first().and_then(|row| row[0].as_text()) {
            return Ok(Some(project.clone()));
        }
        let live = bounded_rows(
            self,
            "SELECT id FROM g_gest_projects WHERE scope_key='combined' AND archived_at IS NULL AND typeof(id)='text' ORDER BY id LIMIT 2",
            vec![],
            2,
            128,
            budget,
        )
        .await?;
        // The query selects text IDs only.
        let [row] = live.as_slice() else {
            return Ok(None);
        };
        let project = row[0].as_text().cloned().unwrap_or_default();
        let checkout = || Value::Text(checkout_id.into());
        self.execute_bound(
            "INSERT INTO g_project_binding(checkout_id,project_id,root) SELECT checkout_id,?2,root FROM g_checkout WHERE checkout_id=?1",
            vec![checkout(), Value::Text(project.clone())],
        )
        .await?;
        self.execute_bound(
            "INSERT INTO g_checkout_project(checkout_id,project_id) SELECT checkout_id,?2 FROM g_checkout WHERE checkout_id=?1",
            vec![checkout(), Value::Text(project.clone())],
        )
        .await?;
        self.admit_project_binding(budget).await?;
        Ok(Some(project))
    }

    /// Admit the binding of a project to the registered checkout, as `issue init` writes it.
    ///
    /// The `g_project_binding` and `g_checkout_project` tables are both empty, or each
    /// holds one row. Both rows then name the registered checkout and the Gest ID of an
    /// admitted project that is not archived, and the `g_project_binding` row holds
    /// the exact root of the checkout. The caller admits the issues first.
    /// # Arguments
    /// * `work` - The operation's content ledger.
    /// # Returns
    /// Success for an empty or exact binding.
    /// # Errors
    /// Refuses every other row in the two tables, exhausted ceilings and SQL failures.
    pub(super) async fn admit_project_binding(
        &mut self,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        if bounded_rows(self, BINDING, vec![], 1, 64, work).await? != vec![vec![Value::Integer(1)]]
        {
            return Err(StorageError::state("unsupported project binding state"));
        }
        Ok(())
    }

    /// Prove one issue by replaying its one artifact and comparing every row that it gives.
    ///
    /// The proof checks that each table that the full proof keeps empty in every repository has no
    /// row, with one fixed query per table. The `tkt-K` tag must have one `tagxref` row, whose RID names a private blob
    /// with a local receive record. The artifact must be one canonical
    /// creation with this K.
    ///
    /// No row that [`ISSUE_ROWS`] counts may name the artifact,
    /// its hash or the ticket. The `event`, `tagxref`, `ticket`,
    /// `ticketchng` and `combined` typed rows of the issue must equal the replay, and
    /// the other kind may hold no `combined` row with its Gest ID. A task needs a
    /// `combined` project row with its project ID, or the proof refuses with
    /// [`NO_PROJECT`]. The full proof admits such a task.
    ///
    /// The proof replays only this one artifact, and reads the rows of this issue by
    /// an index or a primary key, so its cost does not grow with the repository. The
    /// proof does not see a row that no index of the
    /// issue reaches. Such a row is a second blob with the same receipt, an `mlink` row
    /// whose `pmid` is the artifact, a `plink` row whose `baseid` is the artifact, or a
    /// typed row in another scope. Only the full proof refuses those.
    /// # Arguments
    /// * `principal` - The authenticated owner, who may read private content.
    /// * `ticket_id` - The K card of the issue.
    /// * `limits` - The ceilings of the artifact and of each row.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The ticket ID, native name and record of the issue.
    /// # Errors
    /// Refuses a row in one of the tables that must stay empty with `unsupported nonempty
    /// table:` and its name. Refuses an unknown ticket ID with `issue ticket not found`,
    /// and every difference with [`DIFFERS`] or `recording native projection differs`.
    /// Refuses a task without its project with [`NO_PROJECT`]. Also refuses an artifact
    /// that is not a canonical creation, exhausted ceilings and SQL failures.
    pub(super) async fn prove_issue(
        &mut self,
        principal: &Principal,
        ticket_id: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<IssueTicket, StorageError> {
        self.prove_creation(principal, ticket_id, limits, work, parse)
            .await
            .map(|(ticket, _)| ticket)
    }

    /// Prove one issue as [`Self::prove_issue`] does, and give the declaration that its
    /// creation names.
    /// # Arguments
    /// * `principal` - The authenticated owner, who may read private content.
    /// * `ticket_id` - The K card of the issue.
    /// * `limits` - The ceilings of the artifact and of each row.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The issue, and the fields of the source registry that its creation holds.
    /// # Errors
    /// Gives the refusals of [`Self::prove_issue`].
    pub(super) async fn prove_creation(
        &mut self,
        principal: &Principal,
        ticket_id: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(IssueTicket, RegistryFields), StorageError> {
        let (creation, issue) = self
            .prove_ticket(principal, ticket_id, limits, work, parse)
            .await?;
        Ok((
            issue,
            RegistryFields {
                declaration: creation.declaration(),
                paths: creation.paths(),
            },
        ))
    }

    /// Prove one ticket as [`Self::prove_issue`] does, and give its creation with each
    /// change.
    /// # Arguments
    /// * `principal` - The authenticated owner, who may read private content.
    /// * `ticket_id` - The K card of the ticket.
    /// * `limits` - The ceilings of the artifact and of each row.
    /// * `work` - The operation's content ledger.
    /// * `parse` - The operation's parser ledger.
    /// # Returns
    /// The replayed creation, and the issue.
    /// # Errors
    /// Gives the refusals of [`Self::prove_issue`].
    pub(super) async fn prove_ticket(
        &mut self,
        principal: &Principal,
        ticket_id: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<(Creation, IssueTicket), StorageError> {
        self.require_recording_empty_tables().await?;
        let differs = || StorageError::state(DIFFERS);
        let row_bytes = limits
            .parser
            .input_bytes
            .saturating_mul(2)
            .saturating_add(512);
        let tag = format!("tkt-{ticket_id}");
        // The creation is the oldest artifact of the ticket. Each later one is a change.
        let found = bounded_rows(self, "SELECT t.tagid,x.rid,b.uuid,b.rcvid FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname=?1 ORDER BY x.mtime,x.rid", vec![Value::Text(tag.clone())], limits.parser.entries.max(1), 256, work).await?;
        let mut artifacts = Vec::new();
        for row in &found {
            let [
                Value::Integer(tagid),
                Value::Integer(rid),
                Value::Text(hash),
                Value::Integer(receipt),
            ] = row.as_slice()
            else {
                return Err(differs());
            };
            artifacts.push((*tagid, *rid, hash.clone(), *receipt));
        }
        let Some((tagid, rid, hash, receipt)) = artifacts.first().cloned() else {
            return Err(StorageError::state("issue ticket not found"));
        };
        let one = Value::Integer(1);
        let all = Value::Integer(artifacts.len() as i64);
        // Only the one creation of a Git entry that `gos v source publish` published is
        // public, and the checks below prove that kind once the creation is read.
        let public = bounded_rows(
            self,
            "SELECT NOT EXISTS(SELECT 1 FROM private WHERE rid=?1)",
            vec![Value::Integer(rid)],
            1,
            64,
            work,
        )
        .await?
            == vec![vec![one.clone()]];
        if public && artifacts.len() != 1 {
            return Err(differs());
        }
        for (other, rid, _, receipt) in &artifacts {
            let counts = bounded_rows(
                self,
                if public {
                    PUBLIC_ISSUE_ROWS
                } else {
                    ISSUE_ROWS
                },
                vec![
                    Value::Text(tag.clone()),
                    Value::Integer(tagid),
                    Value::Integer(*rid),
                    Value::Text(ticket_id.into()),
                ],
                1,
                128,
                work,
            )
            .await?;
            let held = Value::Integer(i64::from(!public));
            if *other != tagid
                || counts != vec![vec![one.clone(), all.clone(), held, Value::Integer(0)]]
            {
                return Err(differs());
            }
            let local = bounded_rows(
                self,
                "SELECT uid,nonce,ipaddr,typeof(mtime) FROM rcvfrom WHERE rcvid=?1 AND rcvid>1",
                vec![Value::Integer(*receipt)],
                1,
                128,
                work,
            )
            .await?;
            if local
                != vec![vec![
                    Value::Integer(0),
                    Value::Null,
                    Value::Null,
                    Value::Text("real".into()),
                ]]
            {
                return Err(differs());
            }
        }
        let (content_rid, content_receipt, bytes) =
            self.recorded_content(principal, &hash, work).await?;
        let mut creation = derive_creation(self, &bytes, parse, work).await?;
        drop(bytes);
        if (content_rid, content_receipt) != (rid, receipt) || creation.ticket_id != ticket_id {
            return Err(differs());
        }
        self.replay_changes(
            principal,
            &mut creation,
            tagid,
            rid,
            limits.parser.entries,
            work,
            parse,
        )
        .await?;
        // Each change has its own receive record, as each write of Gossil does.
        let receipts: BTreeSet<i64> = artifacts
            .iter()
            .map(|(_, _, _, receipt)| *receipt)
            .collect();
        if creation.changes.len().saturating_add(1) != artifacts.len()
            || receipts.len() != artifacts.len()
        {
            return Err(differs());
        }
        // A public creation is the creation of a Git entry, which holds a declaration and no
        // path patterns.
        if public
            && !(matches!(creation.record, IssueRecord::Artifact(_))
                && creation.declaration().is_some()
                && creation.paths().is_none())
        {
            return Err(differs());
        }
        let issue = admitted(rid, &hash, tagid, &creation);
        if !self
            .issue_events(&creation, rid, &hash, tagid, row_bytes, work)
            .await?
        {
            return Err(StorageError::state("recording native projection differs"));
        }
        work.count_comparison();
        work.count_comparison();
        let ticket_columns = column_names(self, "ticket", work).await?;
        let change_columns = column_names(self, "ticketchng", work).await?;
        let tickets = bounded_rows(
            self,
            "SELECT * FROM ticket WHERE tkt_uuid=?1",
            vec![Value::Text(ticket_id.into())],
            2,
            row_bytes,
            work,
        )
        .await?;
        let [ticket] = tickets.as_slice() else {
            return Err(differs());
        };
        let tkt_id = Value::Integer(scalar_i64(&[ticket.iter().take(1).cloned().collect()])?);
        let (expected_ticket, expected_changes) =
            native_rows(&ticket_columns, &change_columns, &creation, rid, &tkt_id);
        let changes = bounded_rows(
            self,
            "SELECT * FROM ticketchng WHERE tkt_id=?1 ORDER BY tkt_rid",
            vec![tkt_id.clone()],
            expected_changes.len().saturating_add(1),
            row_bytes,
            work,
        )
        .await?;
        let gest_id = creation.typed_values().remove(0);
        let typed = bounded_rows(
            self,
            creation.kind.typed_one,
            vec![gest_id.clone()],
            2,
            row_bytes,
            work,
        )
        .await?;
        let mut others = false;
        for other in KINDS {
            if other.table != creation.kind.table {
                let held = bounded_rows(
                    self,
                    other.typed_one,
                    vec![gest_id.clone()],
                    1,
                    row_bytes,
                    work,
                )
                .await?;
                others |= !held.is_empty();
            }
        }
        if *ticket != expected_ticket
            || changes != expected_changes
            || typed != vec![typed_row(&creation)]
            || others
        {
            return Err(differs());
        }
        for _ in 0..3 {
            work.count_comparison();
        }
        if let IssueRecord::Task(_) = creation.record {
            let project = creation
                .typed_values()
                .get(1)
                .cloned()
                .unwrap_or(Value::Null);
            let held = bounded_rows(
                self,
                "SELECT count(*) FROM g_gest_projects WHERE scope_key='combined' AND id=?1",
                vec![project],
                1,
                64,
                work,
            )
            .await?;
            if held != vec![vec![Value::Integer(1)]] {
                return Err(StorageError::state(NO_PROJECT));
            }
        }
        Ok((creation, issue.ticket))
    }
}

impl LocalOwnerRepository {
    /// Store the creation artifact of one private task, project or Gest artifact in one
    /// transaction.
    ///
    /// The call runs the checks of each command. It parses the artifact and checks that
    /// it is one canonical creation. It refuses an entry of the source registry, which holds a
    /// `gossil_declaration`, because [`Self::write_private_records`] stores it with its
    /// declaration. It checks that no row holds its ticket ID, tag,
    /// artifact or Gest ID, and that the project of a task exists and is not archived.
    /// It then writes the native rows of a private Fossil ticket and one typed row,
    /// runs the checks of each command again, and commits. Each check uses an index,
    /// so the cost of the call does not grow with the repository.
    /// # Arguments
    /// * `request` - The creation artifact and the requested scope.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// The stored ticket ID, native name and record.
    /// # Errors
    /// Gives the refusals of the checks of each command, and refuses an artifact that is
    /// not one canonical creation. Also refuses a ticket ID, tag, artifact or Gest ID that a row already holds, a task whose project
    /// is missing or archived, exhausted ceilings and SQL failures. The refusal writes
    /// nothing.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, IssueTicket, LocalOwnerRepository,
    ///     PrivateIssueRequest, StorageError};
    /// async fn store(owner: &mut LocalOwnerRepository, artifact: &[u8], limits: IssueLimits)
    ///     -> Result<IssueTicket, StorageError> {
    ///     owner.create_private_issue(PrivateIssueRequest { artifact },
    ///         limits).await
    /// }
    /// ```
    pub async fn create_private_issue(
        &mut self,
        request: PrivateIssueRequest<'_>,
        limits: IssueLimits,
    ) -> Result<IssueTicket, StorageError> {
        self.write_private_issue(request.artifact, None, limits)
            .await
    }

    /// Store one private project creation and bind it to the registered checkout, in one transaction.
    ///
    /// `issue init` makes this write. The call writes the rows of
    /// [`Self::create_private_issue`], one `g_project_binding` row with the root of the
    /// checkout, and one `g_checkout_project` row. It runs the checks of each command
    /// before and after the write, and then commits.
    /// # Arguments
    /// * `request` - The project creation artifact and the checkout ID.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// The stored ticket ID, native name and project record.
    /// # Errors
    /// Refuses an artifact that is not one canonical project creation, a checkout that
    /// is not registered or already has a bound project, a repository that already
    /// holds a project, and each refusal of
    /// [`Self::create_private_issue`]. The refusal writes nothing.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, IssueTicket, LocalOwnerRepository,
    ///     ProjectInitRequest, StorageError};
    /// async fn init(owner: &mut LocalOwnerRepository, artifact: &[u8], limits: IssueLimits)
    ///     -> Result<IssueTicket, StorageError> {
    ///     owner.init_private_project(ProjectInitRequest { artifact, checkout_id: "work" },
    ///         limits).await
    /// }
    /// ```
    pub async fn init_private_project(
        &mut self,
        request: ProjectInitRequest<'_>,
        limits: IssueLimits,
    ) -> Result<IssueTicket, StorageError> {
        self.write_private_issue(request.artifact, Some(request.checkout_id), limits)
            .await
    }

    /// Bind a checkout with no project to the one live project of the repository, as
    /// Gest binds the live project of a repository when one exists.
    ///
    /// It writes no ticket, only the two binding rows of the checkout.
    /// # Arguments
    /// * `checkout_id` - The ID of the checkout.
    /// * `limits` - Finite content and parser ceilings for the whole call. The SQL
    ///   ceilings are not used.
    /// # Returns
    /// The Gest ID of the bound project, or `None` when the repository holds no live
    /// project, or more than one.
    /// # Errors
    /// Fails with the refusals of the checks of each command, exhausted ceilings and
    /// SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, LocalOwnerRepository, StorageError};
    /// async fn bind(owner: &mut LocalOwnerRepository, limits: IssueLimits)
    ///     -> Result<Option<String>, StorageError> {
    ///     owner.bind_live_project("second", limits).await
    /// }
    /// ```
    pub async fn bind_live_project(
        &mut self,
        checkout_id: &str,
        limits: IssueLimits,
    ) -> Result<Option<String>, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        ParseWork::new(limits.admission.parser)?;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            tx.require_recording_empty_tables().await?;
            tx.bind_one_live_project(checkout_id, &mut budget).await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// Return the Gest ID of the project bound to a checkout, after the checks of each command.
    ///
    /// It changes nothing.
    /// # Arguments
    /// * `checkout_id` - The ID of the checkout.
    /// * `limits` - Finite content and parser ceilings for the whole call. The SQL
    ///   ceilings are not used.
    /// # Returns
    /// The Gest ID of the bound project, or `None` when the checkout has no binding.
    /// # Errors
    /// Fails with the refusals of the checks of each command, exhausted ceilings and
    /// SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, LocalOwnerRepository, StorageError};
    /// async fn project(owner: &mut LocalOwnerRepository, limits: IssueLimits)
    ///     -> Result<Option<String>, StorageError> {
    ///     owner.bound_project("work", limits).await
    /// }
    /// ```
    pub async fn bound_project(
        &mut self,
        checkout_id: &str,
        limits: IssueLimits,
    ) -> Result<Option<String>, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        ParseWork::new(limits.admission.parser)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            let rows = bounded_rows(
                &mut tx,
                "SELECT project_id FROM g_checkout_project WHERE checkout_id=?1",
                vec![Value::Text(checkout_id.into())],
                1,
                128,
                &mut budget,
            )
            .await?;
            Ok(rows.first().and_then(|row| row[0].as_text().cloned()))
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Store one creation artifact, and bind a project to a checkout when one is named.
    /// # Arguments
    /// * `bytes` - The complete creation artifact.
    /// * `checkout` - The checkout to bind the project to, for `issue init` only.
    /// * `limits` - Finite content, parser and SQL ceilings for the whole call.
    /// # Returns
    /// The stored ticket ID, native name and record.
    /// # Errors
    /// Each refusal of [`Self::create_private_issue`] and [`Self::init_private_project`].
    async fn write_private_issue(
        &mut self,
        bytes: &[u8],
        checkout: Option<&str>,
        limits: IssueLimits,
    ) -> Result<IssueTicket, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut sql = SqlWork {
            rows: limits.sql_rows,
            bytes: limits.sql_bytes,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            // An issue write refuses a row in the tables that must stay empty, such as
            // `g_change` and `g_purged`, as each write of the VCS does.
            tx.require_recording_empty_tables().await?;
            let creation = derive_creation(&mut tx, bytes, &mut parse, &mut budget).await?;
            // A registry entity is stored with its declaration, through the record store.
            if creation.declaration().is_some() {
                return Err(StorageError::state("a registry entity is stored with its declaration by write_private_records"));
            }
            if let Some(checkout) = checkout {
                let free = tx.query_bound_work("SELECT (SELECT count(*) FROM g_checkout WHERE checkout_id=?1),(SELECT count(*) FROM g_checkout_project),(SELECT count(*) FROM g_gest_projects)", vec![Value::Text(checkout.into())], 3, &mut sql, &mut budget).await?;
                if !matches!(creation.record, IssueRecord::Project(_)) || free != vec![vec![Value::Integer(1), Value::Integer(0), Value::Integer(0)]] {
                    return Err(StorageError::state(INIT_REFUSED));
                }
            }
            let name = native_name(bytes, &mut budget)?;
            tx.preflight_creation(&creation, &name, &mut budget, &mut sql).await?;
            tx.execute_bound("INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)", vec![]).await?;
            tx.execute_bound(super::GOSSIL_RECEIVE, vec![]).await?;
            issue_boundary(IssuePhase::Receipt)?;
            tx.store_creation(&self.principal, bytes, &creation, &name, &mut budget, &mut sql).await?;
            issue_boundary(IssuePhase::Typed)?;
            if let Some(checkout) = checkout {
                let project = vec![Value::Text(checkout.into()), creation.typed_values().remove(0)];
                tx.execute_bound("INSERT INTO g_project_binding(checkout_id,project_id,root) SELECT checkout_id,?2,root FROM g_checkout WHERE checkout_id=?1", project.clone()).await?;
                tx.execute_bound("INSERT INTO g_checkout_project(checkout_id,project_id) VALUES(?1,?2)", project).await?;
                issue_boundary(IssuePhase::Binding)?;
            }
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            issue_boundary(IssuePhase::Admission)?;
            Ok(IssueTicket { ticket_id: creation.ticket_id, native_name: name, record: creation.record })
        }
        .await;
        let result = tx.record(result);
        tx.commit().await.and(result)
    }

    /// List every private task and project from its typed row.
    ///
    /// The call runs the checks of each command, and then reads each `combined` typed
    /// row with its ticket ID and artifact name. It replays no artifact and changes
    /// nothing. Its cost grows with the number of issues, and not with the rest of the
    /// repository. `gos v verify` compares the typed rows with the artifacts.
    /// # Arguments
    /// * `limits` - The content ceilings of one row, and the parser input ceiling for
    ///   the width of one row. No ceiling bounds the number of issues or the whole
    ///   list.
    /// # Returns
    /// Each task and project, in the order of the receipts that stored them. The list is
    /// empty when the repository holds no issue.
    /// # Errors
    /// Fails with the refusals of the checks of each command, a typed row that holds
    /// no valid task or project, exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, IssueTicket, LocalOwnerRepository, StorageError};
    /// async fn list(owner: &mut LocalOwnerRepository, limits: IssueLimits)
    ///     -> Result<Vec<IssueTicket>, StorageError> {
    ///     owner.list_private_issues(limits).await
    /// }
    /// ```
    pub async fn list_private_issues(
        &mut self,
        limits: IssueLimits,
    ) -> Result<Vec<IssueTicket>, StorageError> {
        // Ceilings bound each row, not the whole list, as in `verify`.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits.admission)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget)
                .await?;
            tx.read_typed_issues(limits, &mut budget).await
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }

    /// Read one private issue ticket after the checks of each command.
    ///
    /// The call reads the artifact that the `tkt-` tag of the ticket ID names, derives
    /// the ticket again from it, and returns it. It compares no row and changes nothing.
    /// # Arguments
    /// * `ticket_id` - The K card of the ticket.
    /// * `limits` - Finite content and parser ceilings for the whole call. The SQL
    ///   ceilings are not used.
    /// # Returns
    /// The ticket ID, native name and record that the artifact carries.
    /// # Errors
    /// Refuses an unknown ticket ID, the refusals of the checks of each command,
    /// exhausted ceilings and SQL failures.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{IssueLimits, IssueTicket, LocalOwnerRepository, StorageError};
    /// async fn read(owner: &mut LocalOwnerRepository, k: &str, limits: IssueLimits)
    ///     -> Result<IssueTicket, StorageError> {
    ///     owner.read_private_issue(k, limits).await
    /// }
    /// ```
    pub async fn read_private_issue(
        &mut self,
        ticket_id: &str,
        limits: IssueLimits,
    ) -> Result<IssueTicket, StorageError> {
        let mut budget = Budget::new(limits.admission.content)?;
        let mut parse = ParseWork::new(limits.admission.parser)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.check_recording_state(&self.principal, limits.admission, &mut budget).await?;
            let found = bounded_rows(&mut tx, "SELECT b.uuid FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname=?1", vec![Value::Text(format!("tkt-{ticket_id}"))], 1, 128, &mut budget).await?;
            let Some(Value::Text(name)) = found.first().and_then(|row| row.first()) else {
                return Err(StorageError::state("issue ticket not found"));
            };
            let (_, _, bytes) = tx.recorded_content(&self.principal, name, &mut budget).await?;
            let creation = derive_creation(&mut tx, &bytes, &mut parse, &mut budget).await?;
            Ok(IssueTicket { ticket_id: creation.ticket_id, native_name: name.clone(), record: creation.record })
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}

/// Build the admitted issue of one creation, with the `event` and `tagxref` rows that it gives.
/// # Arguments
/// * `rid` - The RID of the artifact.
/// * `hash` - The full native name of the artifact.
/// * `tagid` - The ID of the `tkt-K` tag.
/// * `creation` - The derived creation.
/// # Returns
/// The issue with its expected native rows and its ticket.
fn admitted(rid: i64, hash: &str, tagid: i64, creation: &Creation) -> AdmittedIssue {
    let (comment, brief) = creation.event_text();
    let (event, tagxref) =
        native_issue_rows(rid, tagid, &creation.mtime, &creation.user, comment, brief);
    AdmittedIssue {
        event,
        tagxref,
        ticket: IssueTicket {
            ticket_id: creation.ticket_id.clone(),
            native_name: hash.into(),
            record: creation.record.clone(),
        },
    }
}

/// Give the `event` and `tagxref` rows of one ticket artifact, as Fossil's crosslink
/// writes them.
/// # Arguments
/// * `rid` - The RID of the artifact.
/// * `tagid` - The ID of the `tkt-K` tag.
/// * `mtime` - The native date of its D card.
/// * `user` - Its U card.
/// * `comment` - The comment of the event.
/// * `brief` - The brief of the event.
/// # Returns
/// The `event` row and the `tagxref` row, in the column orders of [`AdmittedIssue`].
fn native_issue_rows(
    rid: i64,
    tagid: i64,
    mtime: &Value,
    user: &str,
    comment: String,
    brief: String,
) -> (Vec<Value>, Vec<Value>) {
    let (rid_value, null) = (Value::Integer(rid), Value::Null);
    (
        vec![
            Value::Text("t".into()),
            mtime.clone(),
            rid_value.clone(),
            Value::Integer(tagid),
            null.clone(),
            null.clone(),
            null.clone(),
            Value::Text(user.into()),
            null.clone(),
            Value::Text(comment),
            Value::Text(brief),
            null.clone(),
        ],
        vec![
            Value::Integer(tagid),
            Value::Integer(1),
            rid_value.clone(),
            rid_value.clone(),
            null,
            mtime.clone(),
            rid_value,
        ],
    )
}

/// Give the `tkt_id` of the one `ticket` row of an issue.
/// # Arguments
/// * `ticket_columns` - The `ticket` column names, in column order.
/// * `held` - The `ticket` rows whose ticket ID is that of the issue.
/// # Returns
/// The integer `tkt_id` of the one row, or `None` for no row, more rows or another type.
fn ticket_key(ticket_columns: &[String], held: &[Vec<Value>]) -> Option<Value> {
    let at = ticket_columns.iter().position(|name| name == "tkt_id")?;
    match held {
        [row] => match row.get(at) {
            Some(Value::Integer(key)) => Some(Value::Integer(*key)),
            _ => None,
        },
        _ => None,
    }
}

/// Say whether a stored `event` row of an issue is the row that its creation gives.
///
/// Each column must be equal, except the date. Fossil's `ticket_rebuild` writes the
/// date again from the D card by its own sums and prints it with 17 digits, so the
/// stored date can differ from Gossil's in the last bits. A date within a millisecond
/// of the D card is the same date, as for a check-in of stock Fossil.
/// # Arguments
/// * `held` - The stored row, in the column order of [`AdmittedIssue::event`].
/// * `expected` - The row that the creation gives.
/// # Returns
/// True when the rows match.
fn event_matches(held: &[Value], expected: &[Value]) -> bool {
    held.len() == expected.len()
        && held
            .iter()
            .zip(expected)
            .enumerate()
            .all(|(index, (held, expected))| {
                held == expected || (index == 1 && same_date(held, expected))
            })
}

/// Say whether a stored date is within a millisecond of the date that replay gives.
/// # Arguments
/// * `held` - The stored date.
/// * `expected` - The Julian day that replay gives, a real or an integer.
/// # Returns
/// True for a stored real or integer within 1e-8 of a day of `expected`.
fn same_date(held: &Value, expected: &Value) -> bool {
    #[allow(
        clippy::cast_precision_loss,
        reason = "a Julian day as an integer is far below 2^53"
    )]
    let julian = match expected {
        Value::Real(julian) => *julian,
        Value::Integer(julian) => *julian as f64,
        _ => return false,
    };
    super::recorded_history::near_date(held, julian)
}

/// Build the `ticket` row and the `ticketchng` rows that a creation and its changes give.
///
/// Fossil's `ticket_rebuild_entry` replays the artifacts of a ticket in the order of their
/// native dates. The `ticket` row holds the newest value of each field, the date of the
/// newest artifact in `tkt_mtime` and the date of the creation in `tkt_ctime`. Each
/// artifact adds one `ticketchng` row. Its columns that the `ticket` table also has hold
/// the values of the `ticket` row after that artifact, since `ticket_insert` copies each
/// such column that the artifact does not set. Its other columns hold the cards of the
/// artifact.
/// # Arguments
/// * `ticket_columns` - The `ticket` column names, in column order.
/// * `change_columns` - The `ticketchng` column names, in column order.
/// * `creation` - The derived creation, with its changes.
/// * `rid` - The RID of the creation artifact.
/// * `tkt_id` - The `tkt_id` of the ticket row.
/// # Returns
/// The expected `ticket` row, and the `ticketchng` rows in the order of their `tkt_rid`.
fn native_rows(
    ticket_columns: &[String],
    change_columns: &[String],
    creation: &Creation,
    rid: i64,
    tkt_id: &Value,
) -> (Vec<Value>, Vec<Vec<Value>>) {
    let ticket = expected_row(
        ticket_columns,
        |name| creation.field(name),
        |column| match column {
            "tkt_id" => Some(tkt_id.clone()),
            "tkt_uuid" => Some(Value::Text(creation.ticket_id.clone())),
            "tkt_mtime" => Some(creation.latest_mtime().clone()),
            "tkt_ctime" => Some(creation.mtime.clone()),
            _ => None,
        },
    );
    let artifacts = std::iter::once((rid, &creation.mtime, &creation.user, &creation.fields))
        .chain(
            creation
                .changes
                .iter()
                .map(|change| (change.rid, &change.mtime, &change.user, &change.fields)),
        );
    let mut changes: Vec<Vec<Value>> = artifacts
        .enumerate()
        .map(|(count, (rid, mtime, user, own))| {
            let value = |name: &str| {
                if ticket_columns.iter().any(|column| column == name) {
                    creation.field_after(count, name)
                } else {
                    own.iter()
                        .find_map(|(field, value)| (field == name).then_some(value.as_str()))
                }
            };
            expected_row(change_columns, value, |column| match column {
                "tkt_id" => Some(tkt_id.clone()),
                "tkt_rid" => Some(Value::Integer(rid)),
                "tkt_mtime" => Some(mtime.clone()),
                "tkt_user" => Some(Value::Text(user.clone())),
                _ => None,
            })
        })
        .collect();
    let at = change_columns.iter().position(|name| name == "tkt_rid");
    changes.sort_by_key(|row| rid_key(row, at));
    (ticket, changes)
}

/// Give the RID of a row of `ticketchng`, the key of its order.
/// # Arguments
/// * `row` - The row.
/// * `at` - The place of the column `tkt_rid`.
/// # Returns
/// The RID, or 0 when the row holds none.
fn rid_key(row: &[Value], at: Option<usize>) -> i64 {
    match at.and_then(|at| row.get(at)) {
        Some(Value::Integer(rid)) => *rid,
        _ => 0,
    }
}

/// Read a native date as a Julian day, as Fossil stores it in `mtime`.
/// # Arguments
/// * `value` - The stored value.
/// # Returns
/// The day, or `None` for a value that is not a number.
#[allow(
    clippy::cast_precision_loss,
    reason = "a Julian day as an integer is far below 2^53"
)]
fn julian_day(value: &Value) -> Option<f64> {
    match value {
        Value::Real(julian) => Some(*julian),
        Value::Integer(julian) => Some(*julian as f64),
        _ => None,
    }
}

/// Build the typed row that one creation gives, `scope_key` first.
/// # Arguments
/// * `creation` - The derived creation.
/// # Returns
/// The row in table column order.
fn typed_row(creation: &Creation) -> Vec<Value> {
    [Value::Text(SCOPE.into())]
        .into_iter()
        .chain(creation.typed_values())
        .collect()
}

/// Read the column names of one native table, in column order.
/// # Arguments
/// * `tx` - The reserved transaction.
/// * `table` - The fixed name of the table.
/// * `work` - The operation's content ledger.
/// # Returns
/// Each column name.
/// # Errors
/// Refuses exhausted ceilings and SQL failures.
async fn column_names(
    tx: &mut WriteTransaction<'_>,
    table: &str,
    work: &mut Budget,
) -> Result<Vec<String>, StorageError> {
    let rows = bounded_rows(
        tx,
        "SELECT name FROM pragma_table_info(?1) ORDER BY cid",
        vec![Value::Text(table.into())],
        128,
        128,
        work,
    )
    .await?;
    Ok(rows
        .iter()
        .map(|row| row[0].as_text().cloned().unwrap_or_default())
        .collect())
}

/// Build the row that a ticket gives a native ticket table.
/// # Arguments
/// * `columns` - The column names, in column order.
/// * `field` - The decoded value of a field column, or `None`.
/// * `special` - The value of a bookkeeping column, or `None` for a field column.
/// # Returns
/// The special value, else the decoded J value as TEXT, else NULL.
fn expected_row<'a>(
    columns: &[String],
    field: impl Fn(&str) -> Option<&'a str>,
    special: impl Fn(&str) -> Option<Value>,
) -> Vec<Value> {
    columns
        .iter()
        .map(|column| {
            special(column).unwrap_or_else(|| {
                field(column).map_or(Value::Null, |value| Value::Text(value.into()))
            })
        })
        .collect()
}

/// Check that the count of issues fits the count ceiling.
/// # Arguments
/// * `total` - The count of issue artifacts.
/// * `n` - The ceiling.
/// # Returns
/// Success when the count fits.
/// # Errors
/// Refuses a count over the ceiling, or one that is not a count.
fn within_count(total: i64, n: usize) -> Result<(), StorageError> {
    if usize::try_from(total).map_or(true, |total| total > n) {
        return Err(StorageError::state("recording SQL count limit"));
    }
    Ok(())
}

/// The RID, name, receipt, tag ID and tag name of one issue row.
type IssueRow<'a> = (&'a i64, &'a String, &'a i64, &'a i64, &'a String);

/// Read one row of the page of issues.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The RID, name, receipt, tag ID and tag name of the issue.
/// # Errors
/// Refuses a row of another shape.
fn issue_row(row: &[Value]) -> Result<IssueRow<'_>, StorageError> {
    match row {
        [
            Value::Integer(rid),
            Value::Text(hash),
            Value::Integer(receipt),
            Value::Integer(tagid),
            Value::Text(tag),
        ] => Ok((rid, hash, receipt, tagid, tag)),
        _ => Err(StorageError::state(DIFFERS)),
    }
}

/// Turn the result of one comparison into a difference that waits.
///
/// A provider failure latches the transaction, so it fails at once.
/// # Arguments
/// * `latched` - True when the transaction latched a provider failure.
/// * `result` - True when the rows match, or the refusal of the read.
/// * `message` - The refusal of rows that differ.
/// # Returns
/// The difference, or `None` when the rows match.
/// # Errors
/// Refuses a latched provider failure.
fn settle_difference(
    latched: bool,
    result: Result<bool, StorageError>,
    message: &str,
) -> Result<Option<StorageError>, StorageError> {
    match result {
        Ok(true) => Ok(None),
        Ok(false) => Ok(Some(StorageError::state(message))),
        Err(error) if latched => Err(error),
        Err(error) => Ok(Some(error)),
    }
}

#[cfg(test)]
#[path = "../../tests/support/storage_issue_ticket.rs"]
mod tests;
