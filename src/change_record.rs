//! Encode, read and carry planned-change records.
//!
//! This module is the canonical encoder, the strict reader and the attachment carrier of the
//! records of record-encoding.md (ENC-01 to ENC-12), as the compartment addressing amendment
//! of 2026-12-08 amends it. It holds no storage, no SQL and no I/O. Bytes go in, and bytes or
//! values come out.
//!
//! This build has six record kinds. They are `compartment`, `logical_change`,
//! `issue_change_link` with the roles `planned_for` and `implements`, `change_version`,
//! `change_point` and `change_done`. [`read`](crate::change_record::read) gives
//! [`ReadOutcome::Unsupported`](crate::change_record::ReadOutcome::Unsupported) for every other kind, for a
//! `schema_version` other than 1, and for an unknown backend, role, member kind or store, as
//! steps 3, 5 and 6 of ENC-06 say. It gives
//! [`ReadOutcome::Invalid`](crate::change_record::ReadOutcome::Invalid) for each other fault.
//!
//! # Examples
//! ```
//! use gossil::change_record::{read, ReadOutcome};
//! let outcome = read(br#"{"record_kind":"change_landing","schema_version":1}"#);
//! assert!(matches!(outcome, ReadOutcome::Unsupported(_)));
//! ```
mod carrier;
mod forms;
mod json;

pub use carrier::{
    Carrier, CarrierError, NotCarrier, carrier_bytes, check_carrier_for, parse_carrier,
};

/// The largest payload, 4 MiB, which a reader checks before it parses (ENC-06 step 1).
pub const MAX_PAYLOAD: usize = 4 * 1024 * 1024;

/// The cumulative work allowance that a reader charges (ENC-06).
///
/// A caller that reads many records passes one allowance to each [`read_with`], so the
/// records together use at most its bytes and nodes. A parse charges every byte of its input
/// first and then one node for each JSON value. A read that would exhaust it is invalid, and
/// the allowance keeps the amounts that the earlier reads left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowance {
    /// The bytes that later parses may still read.
    bytes: usize,
    /// The JSON values that later parses may still make.
    nodes: usize,
}

impl Allowance {
    /// Make an allowance of the given amounts.
    ///
    /// # Arguments
    /// * `bytes` - The payload bytes that the reads may parse in all.
    /// * `nodes` - The JSON values that the reads may make in all.
    ///
    /// # Returns
    /// The allowance.
    pub fn new(bytes: usize, nodes: usize) -> Self {
        Self { bytes, nodes }
    }

    /// Give the bytes that are left.
    ///
    /// # Returns
    /// The bytes that later parses may still read.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Give the nodes that are left.
    ///
    /// # Returns
    /// The JSON values that later parses may still make.
    pub fn nodes(&self) -> usize {
        self.nodes
    }

    /// Charge the bytes of one input.
    ///
    /// # Arguments
    /// * `count` - The length of the input.
    ///
    /// # Returns
    /// Success when the bytes are left.
    ///
    /// # Errors
    /// Returns a diagnostic, and charges nothing, when fewer bytes are left.
    pub(crate) fn take_bytes(&mut self, count: usize) -> Result<(), String> {
        match self.bytes.checked_sub(count) {
            Some(left) => {
                self.bytes = left;
                Ok(())
            }
            None => Err("work allowance of bytes exhausted".to_owned()),
        }
    }

    /// Charge one JSON value.
    ///
    /// # Returns
    /// Success when a node is left.
    ///
    /// # Errors
    /// Returns a diagnostic when no node is left.
    pub(crate) fn take_node(&mut self) -> Result<(), String> {
        match self.nodes.checked_sub(1) {
            Some(left) => {
                self.nodes = left;
                Ok(())
            }
            None => Err("work allowance of nodes exhausted".to_owned()),
        }
    }
}

impl Default for Allowance {
    /// Allow one payload of the largest size, which is [`MAX_PAYLOAD`] bytes and as many
    /// nodes.
    ///
    /// # Returns
    /// The allowance of one read.
    fn default() -> Self {
        Self::new(MAX_PAYLOAD, MAX_PAYLOAD)
    }
}

/// A source backend of version 1 (CHANGE-06, COMP-02).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// A Git repository, named by a registry ID.
    Git,
    /// The native Fossil repository, named by its project code.
    Native,
}

impl Backend {
    /// Give the name of the backend, as a record and the derived tables hold it.
    ///
    /// # Returns
    /// The name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Native => "native",
        }
    }
}

/// The hash algorithm of a commit reference (ENC-03).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitAlgorithm {
    /// SHA1, 40 hex characters, for `git` and `native`.
    Sha1,
    /// SHA-256, 64 hex characters, for `git`.
    Sha256,
    /// SHA3-256, 64 hex characters, for `native`.
    Sha3_256,
}

impl CommitAlgorithm {
    /// Give the name of the algorithm, as a record and the derived tables hold it.
    ///
    /// # Returns
    /// The name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
            Self::Sha3_256 => "sha3-256",
        }
    }
}

/// The object format of a Git repository in a `compartment` declaration (SRC-03).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectFormat {
    /// SHA1 object names of 40 hex characters.
    Sha1,
    /// SHA-256 object names of 64 hex characters.
    Sha256,
}

/// The role of a compartment in its declaration (ENC-03, SRC-03).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Code, held in Git.
    Code,
    /// Agentic files, held in a native compartment.
    Agentic,
}

/// The scope of an entity state reference (ENC-05).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The shared state only; a shared record must use it.
    Shared,
    /// The shared and the private state together.
    Combined,
}

/// An entity identity: a `ChangeId`, an issue identity or a registry entity (ENC-03).
///
/// The field `kind` of the JSON value follows from where the identity appears. It is
/// `artifact` for a change and a registry entry, and `task` for an issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntityId {
    /// The Gest key, 32 characters from `[k-z]`.
    pub key: String,
    /// The host repository ID, 40 lowercase hex characters.
    pub repository_id: String,
    /// The ticket UUID K, 40 lowercase hex characters.
    pub ticket_uuid: String,
}

/// An exact entity state reference (ENC-05).
///
/// The JSON value also holds `kind`, which follows from where the state appears, and the fixed
/// fields `projection_version` and `comparison_algorithm`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntityState {
    /// The host repository ID of the entity.
    pub repository_id: String,
    /// The Gest key of the entity.
    pub key: String,
    /// The ticket UUID of the entity.
    pub ticket_uuid: String,
    /// The set of every native name in `alias_groups`.
    pub contributor_ids: Vec<String>,
    /// The disjoint groups of native names, one group for each byte sequence.
    pub alias_groups: Vec<Vec<String>>,
    /// The scope of the state.
    pub scope: Scope,
}

/// An exact record reference, which names the carrier and the payload by their SHA3-256
/// names (ENC-03).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordRef {
    /// The SHA3-256 name of the carrier attachment.
    pub carrier: String,
    /// The SHA3-256 name of the payload.
    pub payload: String,
}

/// A source repository (ENC-03).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The backend of the source.
    pub backend: Backend,
    /// A registry ID for `git`, the host repository ID for `native`.
    pub repository_id: String,
}

/// A commit reference (ENC-03).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitRef {
    /// The hash algorithm of the commit.
    pub algorithm: CommitAlgorithm,
    /// The full lowercase hex object ID.
    pub oid: String,
    /// The source repository of the commit.
    pub source_repository: Source,
}

/// One member of a point (ENC-03, as the compartment addressing amendment adds it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Member {
    /// A native check-in of a native compartment.
    Checkin {
        /// The host repository ID or the registry ID of an added native compartment.
        compartment: String,
        /// The full native check-in hash, 40 or 64 hex characters.
        checkin: String,
    },
    /// A `change_version` record of the same change.
    Version(RecordRef),
    /// The exact state of a task, in the `gest` compartment of its project.
    State {
        /// The Gest key of the project.
        project: String,
        /// The exact state of the task.
        state: EntityState,
    },
}

/// A `compartment` declaration of a registry entry (SRC-03).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompartmentDeclaration {
    /// The registry entity, whose key is the registry ID.
    pub registry: EntityId,
    /// The backend of the compartment.
    pub backend: Backend,
    /// The role: `code` for `git`, `agentic` for `native`.
    pub role: Role,
    /// The Git object format, or `None` for `native`.
    pub object_format: Option<ObjectFormat>,
    /// The root commits for `git`, sorted when encoded; empty for `native`.
    pub anchor_commits: Vec<String>,
}

/// A `logical_change` declaration (CHANGE-06).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalChange {
    /// The change.
    pub change_id: EntityId,
    /// The exact state of the change entity.
    pub entity_state: EntityState,
    /// The source repository, or `None` when not yet known.
    pub source_repository: Option<Source>,
    /// The planned base, in order, or `None` for no plan.
    pub planned_base: Option<Vec<CommitRef>>,
    /// The declarations that this one replaces.
    pub supersedes: Vec<RecordRef>,
}

/// An `issue_change_link` record of the role `planned_for` (CHANGE-06).
///
/// Its JSON value also holds `role: "planned_for"` and `versions: []`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedForLink {
    /// The change.
    pub change_id: EntityId,
    /// The association ID, 32 characters from `[k-z]`.
    pub relation_id: String,
    /// The issue.
    pub issue: EntityId,
    /// The exact state of the issue.
    pub issue_state: EntityState,
    /// The exact declaration of the change.
    pub declaration: RecordRef,
    /// Whether the association is live.
    pub active: bool,
    /// The link records that this one replaces.
    pub supersedes: Vec<RecordRef>,
}

/// A `change_version` record (CHANGE-06).
///
/// Its JSON value also holds `external_change: null`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeVersion {
    /// The change.
    pub change_id: EntityId,
    /// The resolution that the version realizes, or `None` for a bound commit.
    pub resolution: Option<RecordRef>,
    /// The commit of the version.
    pub commit: CommitRef,
    /// The parents of the commit, in order.
    pub actual_parents: Vec<CommitRef>,
    /// The versions that this one replaces.
    pub supersedes: Vec<RecordRef>,
}

/// An `issue_change_link` record of the role `implements` (CHANGE-05, CHANGE-06, COMP-04).
///
/// Its JSON value also holds `role: "implements"` and `declaration: null`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImplementsLink {
    /// The change.
    pub change_id: EntityId,
    /// The association ID, 32 characters from `[k-z]`.
    pub relation_id: String,
    /// The issue.
    pub issue: EntityId,
    /// The exact state of the issue.
    pub issue_state: EntityState,
    /// The finished versions of the change, a nonempty set.
    pub versions: Vec<RecordRef>,
    /// Whether the association is live.
    pub active: bool,
    /// The link records that this one replaces.
    pub supersedes: Vec<RecordRef>,
}

/// A `change_done` record, the final done mark of a change (COMP-04).
///
/// Its JSON value also holds `supersedes: []`, which a done mark always has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeDone {
    /// The change.
    pub change_id: EntityId,
    /// The finished versions of the change, a set that may be empty.
    pub versions: Vec<RecordRef>,
}

/// A `change_point` record (compartment addressing amendment, "The point").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangePoint {
    /// The change.
    pub change_id: EntityId,
    /// The association ID, 32 characters from `[k-z]`.
    pub relation_id: String,
    /// The members, a nonempty set.
    pub members: Vec<Member>,
    /// Whether the point is live.
    pub active: bool,
    /// The points that this one replaces.
    pub supersedes: Vec<RecordRef>,
}

/// One record of a kind that this build reads and writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// A `compartment` declaration.
    Compartment(CompartmentDeclaration),
    /// A `logical_change` declaration.
    LogicalChange(LogicalChange),
    /// An `issue_change_link` of the role `planned_for`.
    PlannedFor(PlannedForLink),
    /// A `change_version`.
    ChangeVersion(ChangeVersion),
    /// A `change_point`.
    ChangePoint(ChangePoint),
    /// An `issue_change_link` of the role `implements`.
    Implements(ImplementsLink),
    /// A `change_done`.
    ChangeDone(ChangeDone),
}

/// The record kinds of this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    /// `compartment`.
    Compartment,
    /// `logical_change`.
    LogicalChange,
    /// `issue_change_link`.
    IssueChangeLink,
    /// `change_version`.
    ChangeVersion,
    /// `change_point`.
    ChangePoint,
    /// `change_done`.
    ChangeDone,
}

impl RecordKind {
    /// Give the name of the kind, as `record_kind` and the carrier filename hold it.
    ///
    /// # Returns
    /// The name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compartment => "compartment",
            Self::LogicalChange => "logical_change",
            Self::IssueChangeLink => "issue_change_link",
            Self::ChangeVersion => "change_version",
            Self::ChangePoint => "change_point",
            Self::ChangeDone => "change_done",
        }
    }

    /// Find the built kind of a name.
    ///
    /// # Arguments
    /// * `name` - A `record_kind` value.
    ///
    /// # Returns
    /// The kind, or `None` when this build lacks it.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Compartment,
            Self::LogicalChange,
            Self::IssueChangeLink,
            Self::ChangeVersion,
            Self::ChangePoint,
            Self::ChangeDone,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == name)
    }
}

impl Record {
    /// Give the done mark of a `change_done` record.
    /// # Returns
    /// The done mark, or `None` for a record of another kind.
    /// # Examples
    /// ```
    /// use gossil::change_record::{ChangeDone, EntityId, Record};
    /// let id = EntityId { key: "k".repeat(32), repository_id: "r".into(), ticket_uuid: "t".into() };
    /// let done = ChangeDone { change_id: id, versions: Vec::new() };
    /// assert_eq!(Record::ChangeDone(done.clone()).into_done(), Some(done));
    /// ```
    #[must_use]
    pub fn into_done(self) -> Option<ChangeDone> {
        match self {
            Self::ChangeDone(done) => Some(done),
            _ => None,
        }
    }

    /// Give the kind of the record.
    ///
    /// # Returns
    /// The kind.
    pub fn kind(&self) -> RecordKind {
        match self {
            Self::Compartment(_) => RecordKind::Compartment,
            Self::LogicalChange(_) => RecordKind::LogicalChange,
            Self::PlannedFor(_) => RecordKind::IssueChangeLink,
            Self::ChangeVersion(_) => RecordKind::ChangeVersion,
            Self::ChangePoint(_) => RecordKind::ChangePoint,
            Self::Implements(_) => RecordKind::IssueChangeLink,
            Self::ChangeDone(_) => RecordKind::ChangeDone,
        }
    }

    /// Give the K that the carrier of the record must target (ENC-07).
    ///
    /// # Returns
    /// The ticket UUID of `registry` for a declaration, else of `change_id`.
    pub fn target_k(&self) -> &str {
        match self {
            Self::Compartment(record) => &record.registry.ticket_uuid,
            Self::LogicalChange(record) => &record.change_id.ticket_uuid,
            Self::PlannedFor(record) => &record.change_id.ticket_uuid,
            Self::ChangeVersion(record) => &record.change_id.ticket_uuid,
            Self::ChangePoint(record) => &record.change_id.ticket_uuid,
            Self::Implements(record) => &record.change_id.ticket_uuid,
            Self::ChangeDone(record) => &record.change_id.ticket_uuid,
        }
    }
}

/// The result of reading payload bytes (ENC-06).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    /// Every check passed. The record is boxed, because it is much larger than a diagnostic.
    Valid(Box<Record>),
    /// The record is of a kind, version or value that this build does not know. Keep its
    /// bytes, read-only (checks 3, 5 and 6).
    Unsupported(String),
    /// The record breaks a rule. Keep it as an invalid row with this diagnostic.
    Invalid(String),
}

/// Write the canonical payload bytes of a record (ENC-01).
///
/// The encoder sorts each set. It checks no value form, so a record with a bad value, such as
/// a short hash or two set members with one payload, gives bytes that [`read`] refuses. A
/// writer uses [`encode_checked`].
///
/// # Arguments
/// * `record` - The record.
///
/// # Returns
/// The payload bytes, with no final newline.
pub fn encode(record: &Record) -> Vec<u8> {
    json::canonical(&forms::to_value(record))
}

/// Write the canonical payload bytes of a record, and read them back with every check.
///
/// # Arguments
/// * `record` - The record.
///
/// # Returns
/// The payload bytes.
///
/// # Errors
/// Returns the diagnostic of [`read`] when the bytes are not a valid record.
pub fn encode_checked(record: &Record) -> Result<Vec<u8>, String> {
    let bytes = encode(record);
    match read(&bytes) {
        ReadOutcome::Valid(_) => Ok(bytes),
        ReadOutcome::Unsupported(diagnostic) | ReadOutcome::Invalid(diagnostic) => Err(diagnostic),
    }
}

/// Read payload bytes with the allowance of one payload.
///
/// # Arguments
/// * `bytes` - The payload bytes from storage.
///
/// # Returns
/// The record, or why it is unsupported or invalid.
pub fn read(bytes: &[u8]) -> ReadOutcome {
    read_with(bytes, &mut Allowance::default())
}

/// Read payload bytes with every check of ENC-06, in its order.
///
/// # Arguments
/// * `bytes` - The payload bytes from storage.
/// * `allowance` - The cumulative work allowance that the parse charges.
///
/// # Returns
/// The record, or why it is unsupported or invalid.
pub fn read_with(bytes: &[u8], allowance: &mut Allowance) -> ReadOutcome {
    if bytes.len() > MAX_PAYLOAD {
        return ReadOutcome::Invalid(format!("payload over {MAX_PAYLOAD} bytes"));
    }
    match json::parse(bytes, allowance) {
        Ok(value) => forms::admit(&value, bytes),
        Err(diagnostic) => ReadOutcome::Invalid(diagnostic),
    }
}

/// Give the payload hash, which is the SHA3-256 name of the payload bytes (ENC-10).
///
/// # Arguments
/// * `payload` - The payload bytes.
///
/// # Returns
/// 64 lowercase hex characters.
pub fn payload_hash(payload: &[u8]) -> String {
    sha3_name(payload)
}

/// Give the carrier hash, which is the SHA3-256 name of the attachment bytes (ENC-10).
///
/// # Arguments
/// * `carrier` - The carrier bytes.
///
/// # Returns
/// 64 lowercase hex characters.
pub fn carrier_hash(carrier: &[u8]) -> String {
    sha3_name(carrier)
}

/// Give the SHA3-256 name of bytes, whatever the hash policy of the repository.
///
/// # Arguments
/// * `bytes` - The bytes.
///
/// # Returns
/// 64 lowercase hex characters.
fn sha3_name(bytes: &[u8]) -> String {
    crate::content_hash::hex(&crate::content_hash::sha3(bytes, 256).unwrap_or_default())
}

/// Check that a string is lowercase hex of one of the given lengths.
///
/// # Arguments
/// * `text` - The string.
/// * `lengths` - The allowed lengths.
///
/// # Returns
/// Whether the string has the form.
pub(crate) fn is_hex(text: &str, lengths: &[usize]) -> bool {
    lengths.contains(&text.len())
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Check that a string is 32 characters from `[k-z]`, as a Gest key, a registry ID or a
/// relation ID is.
///
/// # Arguments
/// * `text` - The string.
///
/// # Returns
/// Whether the string has the form.
pub(crate) fn is_letters(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| matches!(byte, b'k'..=b'z'))
}
