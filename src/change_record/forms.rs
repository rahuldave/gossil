//! Check the fields and value forms of a parsed payload, and build the value of a record.
//!
//! [`admit`] runs steps 3 to 8 of ENC-06 on a parsed payload. [`to_value`] gives the JSON value
//! of a typed record, with each set sorted by the canonical bytes of its elements (ENC-01).
use std::collections::{BTreeMap, BTreeSet};

use super::json::{Value, canonical};
use super::{
    Backend, ChangeDone, ChangePoint, ChangeVersion, CommitAlgorithm, CommitRef,
    CompartmentDeclaration, EntityId, EntityState, ImplementsLink, LogicalChange, Member,
    ObjectFormat, PlannedForLink, ReadOutcome, Record, RecordKind, RecordRef, Role, Scope, Source,
    encode, is_hex, is_letters,
};

/// The members of one JSON object.
type Map = BTreeMap<String, Value>;

/// The result of one form check, which is the value or a diagnostic of an invalid record.
type Form<T> = Result<T, String>;

/// The backends of version 1 (CHANGE-06).
const BACKENDS: [&str; 2] = ["git", "native"];

/// The compartment roles of version 1 (SRC-03).
const ROLES: [&str; 2] = ["code", "agentic"];

/// The member kinds of version 1 (ENC-03).
const MEMBER_KINDS: [&str; 3] = ["checkin", "version", "state"];

/// The compartment stores of version 1 (ENC-03).
const STORES: [&str; 2] = ["native", "gest"];

/// The record kinds of version 1 that this build does not read.
const UNBUILT: [&str; 4] = [
    "change_relation",
    "change_resolution",
    "change_lineage",
    "change_landing",
];

/// The fixed `projection_version` of an entity state (ENC-05).
const PROJECTION_VERSION: &str = "gest-ticket-v1";

/// The fixed `comparison_algorithm` of an entity state (ENC-05).
const COMPARISON_ALGORITHM: &str = "sha3-256-bytes-v1";

/// The fields of an entity identity.
const ENTITY_ID_FIELDS: [&str; 4] = ["key", "kind", "repository_id", "ticket_uuid"];

/// The fields of an entity state reference (ENC-05).
const ENTITY_STATE_FIELDS: [&str; 9] = [
    "alias_groups",
    "comparison_algorithm",
    "contributor_ids",
    "key",
    "kind",
    "projection_version",
    "repository_id",
    "scope",
    "ticket_uuid",
];

/// Give the exact top-level fields of a kind (CHANGE-06, SRC-03).
///
/// # Arguments
/// * `kind` - The record kind.
///
/// # Returns
/// The field names in byte order.
fn kind_fields(kind: RecordKind) -> &'static [&'static str] {
    match kind {
        RecordKind::Compartment => &[
            "anchor_commits",
            "backend",
            "object_format",
            "record_kind",
            "registry",
            "role",
            "schema_version",
        ],
        RecordKind::LogicalChange => &[
            "change_id",
            "entity_state",
            "planned_base",
            "record_kind",
            "schema_version",
            "source_repository",
            "supersedes",
        ],
        RecordKind::IssueChangeLink => &[
            "active",
            "change_id",
            "declaration",
            "issue",
            "issue_state",
            "record_kind",
            "relation_id",
            "role",
            "schema_version",
            "supersedes",
            "versions",
        ],
        RecordKind::ChangeVersion => &[
            "actual_parents",
            "change_id",
            "commit",
            "external_change",
            "record_kind",
            "resolution",
            "schema_version",
            "supersedes",
        ],
        RecordKind::ChangePoint => &[
            "active",
            "change_id",
            "members",
            "record_kind",
            "relation_id",
            "schema_version",
            "supersedes",
        ],
        RecordKind::ChangeDone => &[
            "change_id",
            "record_kind",
            "schema_version",
            "supersedes",
            "versions",
        ],
    }
}

/// Run steps 3 to 8 of ENC-06 on a parsed payload.
///
/// # Arguments
/// * `value` - The parsed payload.
/// * `bytes` - The payload bytes, for the comparison with the canonical encoding.
///
/// # Returns
/// The record, or why it is unsupported or invalid.
pub(super) fn admit(value: &Value, bytes: &[u8]) -> ReadOutcome {
    let Value::Object(top) = value else {
        return ReadOutcome::Invalid("payload is not an object".to_owned());
    };
    let kind = match identify(top) {
        Ok(kind) => kind,
        Err(outcome) => return outcome,
    };
    if let Err(diagnostic) = field_set(top, kind_fields(kind), "payload") {
        return ReadOutcome::Invalid(diagnostic);
    }
    if let Some(diagnostic) = unsupported(kind, top) {
        return ReadOutcome::Unsupported(diagnostic.to_owned());
    }
    let record = match decode(kind, top) {
        Ok(record) => record,
        Err(diagnostic) => return ReadOutcome::Invalid(diagnostic),
    };
    if encode(&record) != bytes {
        return ReadOutcome::Invalid("bytes differ from the canonical encoding".to_owned());
    }
    ReadOutcome::Valid(Box::new(record))
}

/// Read `schema_version` and `record_kind` (ENC-06 step 3).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The built kind of the record.
///
/// # Errors
/// Returns the outcome when the version or the kind is missing, of another type or unknown.
fn identify(top: &Map) -> Result<RecordKind, ReadOutcome> {
    match top.get("schema_version") {
        Some(Value::Int(1)) => {}
        Some(Value::Int(_)) => {
            return Err(ReadOutcome::Unsupported(
                "schema_version other than 1".to_owned(),
            ));
        }
        _ => {
            return Err(ReadOutcome::Invalid(
                "schema_version is missing or not an integer".to_owned(),
            ));
        }
    }
    let Some(Value::Str(name)) = top.get("record_kind") else {
        return Err(ReadOutcome::Invalid(
            "record_kind is missing or not a string".to_owned(),
        ));
    };
    match RecordKind::parse(name) {
        Some(kind) => Ok(kind),
        None if UNBUILT.contains(&name.as_str()) => Err(ReadOutcome::Unsupported(format!(
            "record_kind {name} is not built"
        ))),
        None => Err(ReadOutcome::Unsupported("unknown record_kind".to_owned())),
    }
}

/// Find a value that this build does not know (ENC-06 steps 5 and 6).
///
/// The walk is lenient. It leaves a value of another shape to the form checks of step 7.
///
/// # Arguments
/// * `kind` - The record kind.
/// * `top` - The top object, with its exact fields.
///
/// # Returns
/// A diagnostic when the record is unsupported.
fn unsupported(kind: RecordKind, top: &Map) -> Option<&'static str> {
    match kind {
        RecordKind::Compartment => {
            if unknown(top.get("backend"), &BACKENDS) {
                Some("unknown backend")
            } else {
                unknown(top.get("role"), &ROLES).then_some("unknown role")
            }
        }
        RecordKind::LogicalChange => (unknown_source(top.get("source_repository"))
            || unknown_commits(top.get("planned_base")))
        .then_some("unknown backend"),
        // A role other than `planned_for` and `implements` is invalid (CHANGE-06).
        RecordKind::IssueChangeLink => None,
        RecordKind::ChangeVersion => {
            (unknown_source(field_of(top.get("commit"), "source_repository"))
                || unknown_commits(top.get("actual_parents")))
            .then_some("unknown backend")
        }
        RecordKind::ChangePoint => items(top.get("members"))
            .iter()
            .any(|member| {
                unknown(field_of(Some(member), "kind"), &MEMBER_KINDS)
                    || unknown(
                        field_of(field_of(Some(member), "compartment"), "store"),
                        &STORES,
                    )
            })
            .then_some("unknown member kind or store"),
        RecordKind::ChangeDone => None,
    }
}

/// Look up a field of a value that may not be an object.
///
/// # Arguments
/// * `value` - The value, if any.
/// * `name` - The field.
///
/// # Returns
/// The field, when the value is an object that has it.
fn field_of<'a>(value: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    match value {
        Some(Value::Object(map)) => map.get(name),
        _ => None,
    }
}

/// Give the elements of a value that may not be an array.
///
/// # Arguments
/// * `value` - The value, if any.
///
/// # Returns
/// The elements, or none when the value is not an array.
fn items(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}

/// Tell whether a value is a string outside the known names.
///
/// # Arguments
/// * `value` - The value, if any.
/// * `known` - The known names.
///
/// # Returns
/// Whether the value is an unknown name.
fn unknown(value: Option<&Value>, known: &[&str]) -> bool {
    matches!(value, Some(Value::Str(name)) if !known.contains(&name.as_str()))
}

/// Tell whether a source value has an unknown backend.
///
/// # Arguments
/// * `source` - The source value, if any.
///
/// # Returns
/// Whether its backend is unknown.
fn unknown_source(source: Option<&Value>) -> bool {
    unknown(field_of(source, "backend"), &BACKENDS)
}

/// Tell whether an array of commit references has a source with an unknown backend.
///
/// # Arguments
/// * `commits` - The array value, if any.
///
/// # Returns
/// Whether any source has an unknown backend.
fn unknown_commits(commits: Option<&Value>) -> bool {
    items(commits)
        .iter()
        .any(|commit| unknown_source(field_of(Some(commit), "source_repository")))
}

/// Check that an object has exactly the given fields (ENC-06 step 4).
///
/// # Arguments
/// * `map` - The object.
/// * `names` - The fields that it must have.
/// * `what` - The name of the object in a diagnostic.
///
/// # Returns
/// Success when the fields are exactly the names.
///
/// # Errors
/// Returns a diagnostic for a missing field or another field.
fn field_set(map: &Map, names: &[&str], what: &str) -> Form<()> {
    if let Some(name) = names.iter().find(|name| !map.contains_key(**name)) {
        return Err(format!("{what} lacks the field {name}"));
    }
    if map.len() != names.len() {
        return Err(format!("{what} has a field that is not allowed"));
    }
    Ok(())
}

/// Require an object with exactly the given fields.
///
/// # Arguments
/// * `value` - The value.
/// * `names` - The fields that it must have.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The object.
///
/// # Errors
/// Returns a diagnostic for another type, a missing field or another field.
fn object<'a>(value: &'a Value, names: &[&str], what: &str) -> Form<&'a Map> {
    let Value::Object(map) = value else {
        return Err(format!("{what} is not an object"));
    };
    field_set(map, names, what)?;
    Ok(map)
}

/// Require a string.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The string.
///
/// # Errors
/// Returns a diagnostic for another type.
fn text<'a>(value: &'a Value, what: &str) -> Form<&'a str> {
    match value {
        Value::Str(text) => Ok(text),
        _ => Err(format!("{what} is not a string")),
    }
}

/// Require lowercase hex of one of the given lengths.
///
/// # Arguments
/// * `value` - The value.
/// * `lengths` - The allowed lengths.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The string.
///
/// # Errors
/// Returns a diagnostic for another type or form.
fn hex(value: &Value, lengths: &[usize], what: &str) -> Form<String> {
    let found = text(value, what)?;
    if !is_hex(found, lengths) {
        return Err(format!("{what} is not lowercase hex of its length"));
    }
    Ok(found.to_owned())
}

/// Require 32 characters from `[k-z]`.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The string.
///
/// # Errors
/// Returns a diagnostic for another type or form.
fn letters(value: &Value, what: &str) -> Form<String> {
    let found = text(value, what)?;
    if !is_letters(found) {
        return Err(format!("{what} is not 32 characters from k to z"));
    }
    Ok(found.to_owned())
}

/// Require one fixed string.
///
/// # Arguments
/// * `value` - The value.
/// * `expected` - The string that it must be.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// Success when the value is the string.
///
/// # Errors
/// Returns a diagnostic for any other value.
fn fixed(value: &Value, expected: &str, what: &str) -> Form<()> {
    if matches!(value, Value::Str(found) if found == expected) {
        Ok(())
    } else {
        Err(format!("{what} must be {expected}"))
    }
}

/// Require a boolean.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The boolean.
///
/// # Errors
/// Returns a diagnostic for another type.
fn boolean(value: &Value, what: &str) -> Form<bool> {
    match value {
        Value::Bool(flag) => Ok(*flag),
        _ => Err(format!("{what} is not a boolean")),
    }
}

/// Require a string that names one of the options.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
/// * `options` - Each allowed name and what it gives.
///
/// # Returns
/// What the name gives.
///
/// # Errors
/// Returns a diagnostic for another type or name.
fn choose<T: Copy>(value: &Value, what: &str, options: &[(&str, T)]) -> Form<T> {
    if let Value::Str(found) = value
        && let Some((_, chosen)) = options.iter().find(|(name, _)| name == found)
    {
        return Ok(*chosen);
    }
    Err(format!("{what} is not one of its values"))
}

/// Require an array.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The elements.
///
/// # Errors
/// Returns a diagnostic for another type.
fn array<'a>(value: &'a Value, what: &str) -> Form<&'a [Value]> {
    match value {
        Value::Array(items) => Ok(items),
        _ => Err(format!("{what} is not an array")),
    }
}

/// Require a set: an array whose elements have their form and no duplicate.
///
/// The order is checked later, by the comparison with the canonical bytes.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the set in a diagnostic.
/// * `item` - The form check of one element.
/// * `key` - The identity of an element; two elements with one identity are duplicates.
///
/// # Returns
/// The elements, in their order.
///
/// # Errors
/// Returns a diagnostic for another type, a bad element or a duplicate.
fn set<T>(
    value: &Value,
    what: &str,
    item: impl Fn(&Value) -> Form<T>,
    key: impl Fn(&T) -> String,
) -> Form<Vec<T>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for element in array(value, what)? {
        let parsed = item(element)?;
        if !seen.insert(key(&parsed)) {
            return Err(format!("{what} holds a duplicate"));
        }
        out.push(parsed);
    }
    Ok(out)
}

/// Require an entity identity of one kind (ENC-03).
///
/// # Arguments
/// * `value` - The value.
/// * `kind` - The `kind` that it must have, `artifact` or `task`.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The identity.
///
/// # Errors
/// Returns a diagnostic for any fault of form.
fn entity_id(value: &Value, kind: &str, what: &str) -> Form<EntityId> {
    let map = object(value, &ENTITY_ID_FIELDS, what)?;
    fixed(&map["kind"], kind, &format!("{what}.kind"))?;
    Ok(EntityId {
        key: letters(&map["key"], &format!("{what}.key"))?,
        repository_id: hex(
            &map["repository_id"],
            &[40],
            &format!("{what}.repository_id"),
        )?,
        ticket_uuid: hex(&map["ticket_uuid"], &[40], &format!("{what}.ticket_uuid"))?,
    })
}

/// Require an entity state reference of one kind (ENC-05).
///
/// # Arguments
/// * `value` - The value.
/// * `kind` - The `kind` that it must have, `artifact` or `task`.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The state.
///
/// # Errors
/// Returns a diagnostic for any fault of form, overlapping alias groups, or contributor IDs
/// that differ from the union of the alias groups (ENC-T15).
fn entity_state(value: &Value, kind: &str, what: &str) -> Form<EntityState> {
    let map = object(value, &ENTITY_STATE_FIELDS, what)?;
    fixed(&map["kind"], kind, &format!("{what}.kind"))?;
    fixed(
        &map["projection_version"],
        PROJECTION_VERSION,
        &format!("{what}.projection_version"),
    )?;
    fixed(
        &map["comparison_algorithm"],
        COMPARISON_ALGORITHM,
        &format!("{what}.comparison_algorithm"),
    )?;
    let names = format!("{what}.contributor_ids");
    let contributor_ids = set(
        &map["contributor_ids"],
        &names,
        |name| hex(name, &[40, 64], &names),
        String::clone,
    )?;
    let groups = format!("{what}.alias_groups");
    let alias_groups = set(
        &map["alias_groups"],
        &groups,
        |group| alias_group(group, &groups),
        |group| group.join(","),
    )?;
    let mut union: Vec<&String> = alias_groups.iter().flatten().collect();
    union.sort();
    if union.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(format!("{groups} overlap"));
    }
    let mut contributors: Vec<&String> = contributor_ids.iter().collect();
    contributors.sort();
    if union != contributors {
        return Err(format!("{names} differ from the union of the alias groups"));
    }
    Ok(EntityState {
        repository_id: hex(
            &map["repository_id"],
            &[40],
            &format!("{what}.repository_id"),
        )?,
        key: letters(&map["key"], &format!("{what}.key"))?,
        ticket_uuid: hex(&map["ticket_uuid"], &[40], &format!("{what}.ticket_uuid"))?,
        contributor_ids,
        alias_groups,
        scope: choose(
            &map["scope"],
            &format!("{what}.scope"),
            &[("shared", Scope::Shared), ("combined", Scope::Combined)],
        )?,
    })
}

/// Require one alias group, which is a nonempty set of native names, at most one of each
/// length.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the groups in a diagnostic.
///
/// # Returns
/// The names of the group.
///
/// # Errors
/// Returns a diagnostic for any fault of form.
fn alias_group(value: &Value, what: &str) -> Form<Vec<String>> {
    let group = set(
        value,
        what,
        |name| hex(name, &[40, 64], what),
        String::clone,
    )?;
    let sha1 = group.iter().filter(|name| name.len() == 40).count();
    if group.is_empty() || sha1 > 1 || group.len() - sha1 > 1 {
        return Err(format!(
            "{what} has a group that is empty or has two names of one length"
        ));
    }
    Ok(group)
}

/// Require that a state names the same entity as an identity.
///
/// # Arguments
/// * `id` - The identity.
/// * `state` - The state.
/// * `what` - The name of the state in a diagnostic.
///
/// # Returns
/// Success when the state names the entity.
///
/// # Errors
/// Returns a diagnostic when the key, the repository or the ticket differ.
fn same_entity(id: &EntityId, state: &EntityState, what: &str) -> Form<()> {
    if id.key != state.key
        || id.repository_id != state.repository_id
        || id.ticket_uuid != state.ticket_uuid
    {
        return Err(format!("{what} names another entity"));
    }
    Ok(())
}

/// Require an exact record reference (ENC-03).
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The reference.
///
/// # Errors
/// Returns a diagnostic for any fault of form.
fn record_ref(value: &Value, what: &str) -> Form<RecordRef> {
    let map = object(value, &["carrier", "payload"], what)?;
    Ok(RecordRef {
        carrier: hex(&map["carrier"], &[64], &format!("{what}.carrier"))?,
        payload: hex(&map["payload"], &[64], &format!("{what}.payload"))?,
    })
}

/// Require a set of record references, with no two of one payload (ENC-04).
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the set in a diagnostic.
///
/// # Returns
/// The references.
///
/// # Errors
/// Returns a diagnostic for any fault of form or a duplicate payload.
fn record_refs(value: &Value, what: &str) -> Form<Vec<RecordRef>> {
    set(
        value,
        what,
        |reference| record_ref(reference, what),
        |reference| reference.payload.clone(),
    )
}

/// Require a nullable record reference.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The reference, or `None` for null.
///
/// # Errors
/// Returns a diagnostic for any fault of form.
fn optional_ref(value: &Value, what: &str) -> Form<Option<RecordRef>> {
    match value {
        Value::Null => Ok(None),
        other => record_ref(other, what).map(Some),
    }
}

/// Require a source (ENC-03).
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The source.
///
/// # Errors
/// Returns a diagnostic for any fault of form, or an ID of the other backend.
fn source(value: &Value, what: &str) -> Form<Source> {
    let map = object(value, &["backend", "repository_id"], what)?;
    let backend = choose(
        &map["backend"],
        &format!("{what}.backend"),
        &[("git", Backend::Git), ("native", Backend::Native)],
    )?;
    let id = &map["repository_id"];
    let label = format!("{what}.repository_id");
    let repository_id = match backend {
        Backend::Git => letters(id, &label)?,
        Backend::Native => hex(id, &[40], &label)?,
    };
    Ok(Source {
        backend,
        repository_id,
    })
}

/// Require a commit reference (ENC-03).
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the value in a diagnostic.
///
/// # Returns
/// The reference.
///
/// # Errors
/// Returns a diagnostic for any fault of form, or an algorithm of the other backend.
fn commit(value: &Value, what: &str) -> Form<CommitRef> {
    let map = object(value, &["algorithm", "oid", "source_repository"], what)?;
    let source_repository = source(
        &map["source_repository"],
        &format!("{what}.source_repository"),
    )?;
    let options: &[(&str, CommitAlgorithm)] = match source_repository.backend {
        Backend::Git => &[
            ("sha1", CommitAlgorithm::Sha1),
            ("sha256", CommitAlgorithm::Sha256),
        ],
        Backend::Native => &[
            ("sha1", CommitAlgorithm::Sha1),
            ("sha3-256", CommitAlgorithm::Sha3_256),
        ],
    };
    let algorithm = choose(&map["algorithm"], &format!("{what}.algorithm"), options)?;
    let length = if algorithm == CommitAlgorithm::Sha1 {
        40
    } else {
        64
    };
    Ok(CommitRef {
        algorithm,
        oid: hex(&map["oid"], &[length], &format!("{what}.oid"))?,
        source_repository,
    })
}

/// Require an ordered array of commit references.
///
/// # Arguments
/// * `value` - The value.
/// * `what` - The name of the array in a diagnostic.
///
/// # Returns
/// The references, in order.
///
/// # Errors
/// Returns a diagnostic for any fault of form.
fn commits(value: &Value, what: &str) -> Form<Vec<CommitRef>> {
    array(value, what)?
        .iter()
        .map(|element| commit(element, what))
        .collect()
}

/// Require the compartment value `{id, store}` of a member.
///
/// # Arguments
/// * `value` - The value.
///
/// # Returns
/// The store and the ID.
///
/// # Errors
/// Returns a diagnostic for any fault of form.
fn compartment_value(value: &Value) -> Form<(&str, &str)> {
    let map = object(value, &["id", "store"], "a member compartment")?;
    Ok((
        text(&map["store"], "a member store")?,
        text(&map["id"], "a member compartment ID")?,
    ))
}

/// Require a member of a point (ENC-03).
///
/// # Arguments
/// * `value` - The value.
///
/// # Returns
/// The member.
///
/// # Errors
/// Returns a diagnostic for any fault of form, or a compartment of another store.
fn member(value: &Value) -> Form<Member> {
    let map = object(value, &["compartment", "kind", "ref"], "a member")?;
    let compartment = &map["compartment"];
    let reference = &map["ref"];
    match text(&map["kind"], "a member kind")? {
        "checkin" => {
            let (store, id) = compartment_value(compartment)?;
            if store != "native" {
                return Err("a checkin member needs a native compartment".to_owned());
            }
            if !is_hex(id, &[40]) && !is_letters(id) {
                return Err(
                    "a native compartment ID is not a project code or a registry ID".to_owned(),
                );
            }
            Ok(Member::Checkin {
                compartment: id.to_owned(),
                checkin: hex(reference, &[40, 64], "a checkin member ref")?,
            })
        }
        "version" => {
            if *compartment != Value::Null {
                return Err("a version member needs a null compartment".to_owned());
            }
            Ok(Member::Version(record_ref(
                reference,
                "a version member ref",
            )?))
        }
        _ => {
            let (store, id) = compartment_value(compartment)?;
            if store != "gest" {
                return Err("a state member needs a gest compartment".to_owned());
            }
            if !is_letters(id) {
                return Err("a gest compartment ID is not a Gest key".to_owned());
            }
            Ok(Member::State {
                project: id.to_owned(),
                state: entity_state(reference, "task", "a state member ref")?,
            })
        }
    }
}

/// Give the identity of a member in its set, which is the payload of a version, else its
/// bytes.
///
/// # Arguments
/// * `member` - The member.
///
/// # Returns
/// The identity.
fn member_key(member: &Member) -> String {
    match member {
        Member::Version(reference) => format!("version {}", reference.payload),
        other => String::from_utf8_lossy(&canonical(&member_value(other))).into_owned(),
    }
}

/// Check the value forms of a record and build it (ENC-06 step 7).
///
/// # Arguments
/// * `kind` - The record kind.
/// * `top` - The top object, with its exact fields.
///
/// # Returns
/// The record.
///
/// # Errors
/// Returns the diagnostic of the first fault of form.
fn decode(kind: RecordKind, top: &Map) -> Form<Record> {
    match kind {
        RecordKind::Compartment => decode_compartment(top).map(Record::Compartment),
        RecordKind::LogicalChange => decode_logical_change(top).map(Record::LogicalChange),
        RecordKind::IssueChangeLink => match &top["role"] {
            Value::Str(role) if role == "implements" => {
                decode_implements(top).map(Record::Implements)
            }
            _ => decode_planned_for(top).map(Record::PlannedFor),
        },
        RecordKind::ChangeVersion => decode_change_version(top).map(Record::ChangeVersion),
        RecordKind::ChangePoint => decode_change_point(top).map(Record::ChangePoint),
        RecordKind::ChangeDone => decode_change_done(top).map(Record::ChangeDone),
    }
}

/// Check a `compartment` declaration (SRC-03).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The declaration.
///
/// # Errors
/// Returns the diagnostic of the first fault of form.
fn decode_compartment(top: &Map) -> Form<CompartmentDeclaration> {
    let registry = entity_id(&top["registry"], "artifact", "registry")?;
    let backend = choose(
        &top["backend"],
        "backend",
        &[("git", Backend::Git), ("native", Backend::Native)],
    )?;
    let role = choose(
        &top["role"],
        "role",
        &[("code", Role::Code), ("agentic", Role::Agentic)],
    )?;
    let anchors = &top["anchor_commits"];
    let (object_format, anchor_commits) = match backend {
        Backend::Git => {
            if role != Role::Code {
                return Err("a git compartment must have the role code".to_owned());
            }
            let format = choose(
                &top["object_format"],
                "object_format",
                &[
                    ("sha1", ObjectFormat::Sha1),
                    ("sha256", ObjectFormat::Sha256),
                ],
            )?;
            let length = if format == ObjectFormat::Sha1 { 40 } else { 64 };
            let anchors = set(
                anchors,
                "anchor_commits",
                |anchor| hex(anchor, &[length], "an anchor commit"),
                String::clone,
            )?;
            if anchors.is_empty() {
                return Err("anchor_commits of a git compartment is empty".to_owned());
            }
            (Some(format), anchors)
        }
        Backend::Native => {
            if role != Role::Agentic {
                return Err("a native compartment must have the role agentic".to_owned());
            }
            if top["object_format"] != Value::Null {
                return Err("object_format of a native compartment must be null".to_owned());
            }
            if *anchors != Value::Array(Vec::new()) {
                return Err("anchor_commits of a native compartment must be empty".to_owned());
            }
            (None, Vec::new())
        }
    };
    Ok(CompartmentDeclaration {
        registry,
        backend,
        role,
        object_format,
        anchor_commits,
    })
}

/// Check a `logical_change` declaration (CHANGE-06).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The declaration.
///
/// # Errors
/// Returns the diagnostic of the first fault of form.
fn decode_logical_change(top: &Map) -> Form<LogicalChange> {
    let change_id = entity_id(&top["change_id"], "artifact", "change_id")?;
    let entity_state = entity_state(&top["entity_state"], "artifact", "entity_state")?;
    same_entity(&change_id, &entity_state, "entity_state")?;
    let source_repository = match &top["source_repository"] {
        Value::Null => None,
        other => Some(source(other, "source_repository")?),
    };
    let planned_base = match &top["planned_base"] {
        Value::Null => None,
        other => {
            let base = commits(other, "planned_base")?;
            if base.is_empty() {
                return Err("planned_base is empty, not null".to_owned());
            }
            Some(base)
        }
    };
    Ok(LogicalChange {
        change_id,
        entity_state,
        source_repository,
        planned_base,
        supersedes: record_refs(&top["supersedes"], "supersedes")?,
    })
}

/// Check an `issue_change_link` of the role `planned_for` (CHANGE-06).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The link.
///
/// # Errors
/// Returns the diagnostic of the first fault of form.
fn decode_planned_for(top: &Map) -> Form<PlannedForLink> {
    fixed(&top["role"], "planned_for", "role")?;
    let change_id = entity_id(&top["change_id"], "artifact", "change_id")?;
    let issue = entity_id(&top["issue"], "task", "issue")?;
    let issue_state = entity_state(&top["issue_state"], "task", "issue_state")?;
    same_entity(&issue, &issue_state, "issue_state")?;
    if top["versions"] != Value::Array(Vec::new()) {
        return Err("versions of a planned_for link must be empty".to_owned());
    }
    Ok(PlannedForLink {
        change_id,
        relation_id: letters(&top["relation_id"], "relation_id")?,
        issue,
        issue_state,
        declaration: record_ref(&top["declaration"], "declaration")?,
        active: boolean(&top["active"], "active")?,
        supersedes: record_refs(&top["supersedes"], "supersedes")?,
    })
}

/// Check an `issue_change_link` of the role `implements` (CHANGE-06).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The link.
///
/// # Errors
/// Returns the diagnostic of the first fault of form, a declaration that is not null, and
/// an empty set of versions.
fn decode_implements(top: &Map) -> Form<ImplementsLink> {
    let change_id = entity_id(&top["change_id"], "artifact", "change_id")?;
    let issue = entity_id(&top["issue"], "task", "issue")?;
    let issue_state = entity_state(&top["issue_state"], "task", "issue_state")?;
    same_entity(&issue, &issue_state, "issue_state")?;
    if top["declaration"] != Value::Null {
        return Err("declaration of an implements link must be null".to_owned());
    }
    let versions = record_refs(&top["versions"], "versions")?;
    if versions.is_empty() {
        return Err("versions of an implements link is empty".to_owned());
    }
    Ok(ImplementsLink {
        change_id,
        relation_id: letters(&top["relation_id"], "relation_id")?,
        issue,
        issue_state,
        versions,
        active: boolean(&top["active"], "active")?,
        supersedes: record_refs(&top["supersedes"], "supersedes")?,
    })
}

/// Check a `change_done` (CHANGE-06, COMP-04).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The done mark.
///
/// # Errors
/// Returns the diagnostic of the first fault of form, and a `supersedes` that is not empty,
/// because nothing can replace or withdraw a done mark.
fn decode_change_done(top: &Map) -> Form<ChangeDone> {
    let change_id = entity_id(&top["change_id"], "artifact", "change_id")?;
    if !record_refs(&top["supersedes"], "supersedes")?.is_empty() {
        return Err(
            "supersedes of a change_done must be empty, since a done mark is final".to_owned(),
        );
    }
    Ok(ChangeDone {
        change_id,
        versions: record_refs(&top["versions"], "versions")?,
    })
}

/// Check a `change_version` (CHANGE-06).
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The version.
///
/// # Errors
/// Returns the diagnostic of the first fault of form.
fn decode_change_version(top: &Map) -> Form<ChangeVersion> {
    if top["external_change"] != Value::Null {
        return Err("external_change must be null in version 1".to_owned());
    }
    Ok(ChangeVersion {
        change_id: entity_id(&top["change_id"], "artifact", "change_id")?,
        resolution: optional_ref(&top["resolution"], "resolution")?,
        commit: commit(&top["commit"], "commit")?,
        actual_parents: commits(&top["actual_parents"], "actual_parents")?,
        supersedes: record_refs(&top["supersedes"], "supersedes")?,
    })
}

/// Check a `change_point` (compartment addressing amendment, "The point").
///
/// # Arguments
/// * `top` - The top object.
///
/// # Returns
/// The point.
///
/// # Errors
/// Returns the diagnostic of the first fault of form.
fn decode_change_point(top: &Map) -> Form<ChangePoint> {
    let members = set(&top["members"], "members", member, member_key)?;
    if members.is_empty() {
        return Err("members is empty".to_owned());
    }
    Ok(ChangePoint {
        change_id: entity_id(&top["change_id"], "artifact", "change_id")?,
        relation_id: letters(&top["relation_id"], "relation_id")?,
        members,
        active: boolean(&top["active"], "active")?,
        supersedes: record_refs(&top["supersedes"], "supersedes")?,
    })
}

/// Make a string value.
///
/// # Arguments
/// * `text` - The string.
///
/// # Returns
/// The value.
fn string(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// Make an object value.
///
/// # Arguments
/// * `fields` - Each key and its value.
///
/// # Returns
/// The value.
fn object_value(fields: Vec<(&str, Value)>) -> Value {
    Value::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Make a set value, sorted by the canonical bytes of its elements (ENC-01).
///
/// # Arguments
/// * `items` - The elements.
///
/// # Returns
/// The array value.
fn sorted(mut items: Vec<Value>) -> Value {
    items.sort_by_cached_key(canonical);
    Value::Array(items)
}

/// Make a set value of strings.
///
/// # Arguments
/// * `items` - The strings.
///
/// # Returns
/// The sorted array value.
fn string_set(items: &[String]) -> Value {
    sorted(items.iter().map(|item| string(item)).collect())
}

/// Make the value of an entity identity.
///
/// # Arguments
/// * `id` - The identity.
/// * `kind` - Its `kind`.
///
/// # Returns
/// The value.
fn entity_id_value(id: &EntityId, kind: &str) -> Value {
    object_value(vec![
        ("key", string(&id.key)),
        ("kind", string(kind)),
        ("repository_id", string(&id.repository_id)),
        ("ticket_uuid", string(&id.ticket_uuid)),
    ])
}

/// Make the value of an entity state reference.
///
/// # Arguments
/// * `state` - The state.
/// * `kind` - Its `kind`.
///
/// # Returns
/// The value.
fn entity_state_value(state: &EntityState, kind: &str) -> Value {
    let scope = match state.scope {
        Scope::Shared => "shared",
        Scope::Combined => "combined",
    };
    object_value(vec![
        (
            "alias_groups",
            sorted(
                state
                    .alias_groups
                    .iter()
                    .map(|group| string_set(group))
                    .collect(),
            ),
        ),
        ("comparison_algorithm", string(COMPARISON_ALGORITHM)),
        ("contributor_ids", string_set(&state.contributor_ids)),
        ("key", string(&state.key)),
        ("kind", string(kind)),
        ("projection_version", string(PROJECTION_VERSION)),
        ("repository_id", string(&state.repository_id)),
        ("scope", string(scope)),
        ("ticket_uuid", string(&state.ticket_uuid)),
    ])
}

/// Make the value of a record reference.
///
/// # Arguments
/// * `reference` - The reference.
///
/// # Returns
/// The value.
fn record_ref_value(reference: &RecordRef) -> Value {
    object_value(vec![
        ("carrier", string(&reference.carrier)),
        ("payload", string(&reference.payload)),
    ])
}

/// Make the value of a nullable record reference.
///
/// # Arguments
/// * `reference` - The reference, if any.
///
/// # Returns
/// The value, or null.
fn optional_ref_value(reference: Option<&RecordRef>) -> Value {
    reference.map_or(Value::Null, record_ref_value)
}

/// Make the set value of record references.
///
/// # Arguments
/// * `references` - The references.
///
/// # Returns
/// The sorted array value.
fn record_refs_value(references: &[RecordRef]) -> Value {
    sorted(references.iter().map(record_ref_value).collect())
}

/// Make the value of a source.
///
/// # Arguments
/// * `source` - The source.
///
/// # Returns
/// The value.
fn source_value(source: &Source) -> Value {
    let backend = source.backend.as_str();
    object_value(vec![
        ("backend", string(backend)),
        ("repository_id", string(&source.repository_id)),
    ])
}

/// Make the value of a commit reference.
///
/// # Arguments
/// * `commit` - The reference.
///
/// # Returns
/// The value.
fn commit_value(commit: &CommitRef) -> Value {
    let algorithm = commit.algorithm.as_str();
    object_value(vec![
        ("algorithm", string(algorithm)),
        ("oid", string(&commit.oid)),
        ("source_repository", source_value(&commit.source_repository)),
    ])
}

/// Make the ordered array value of commit references.
///
/// # Arguments
/// * `commits` - The references, in order.
///
/// # Returns
/// The array value.
fn commits_value(commits: &[CommitRef]) -> Value {
    Value::Array(commits.iter().map(commit_value).collect())
}

/// Make the value of a member of a point.
///
/// # Arguments
/// * `member` - The member.
///
/// # Returns
/// The value.
fn member_value(member: &Member) -> Value {
    let compartment =
        |id: &str, store: &str| object_value(vec![("id", string(id)), ("store", string(store))]);
    let (compartment, kind, reference) = match member {
        Member::Checkin {
            compartment: id,
            checkin,
        } => (compartment(id, "native"), "checkin", string(checkin)),
        Member::Version(reference) => (Value::Null, "version", record_ref_value(reference)),
        Member::State { project, state } => (
            compartment(project, "gest"),
            "state",
            entity_state_value(state, "task"),
        ),
    };
    object_value(vec![
        ("compartment", compartment),
        ("kind", string(kind)),
        ("ref", reference),
    ])
}

/// Make the common fields of a change record.
///
/// # Arguments
/// * `kind` - The record kind.
/// * `change_id` - The change.
///
/// # Returns
/// The fields `change_id`, `record_kind` and `schema_version`.
fn common(kind: RecordKind, change_id: &EntityId) -> Vec<(&'static str, Value)> {
    vec![
        ("change_id", entity_id_value(change_id, "artifact")),
        ("record_kind", string(kind.as_str())),
        ("schema_version", Value::Int(1)),
    ]
}

/// Make the JSON value of a record, with each set sorted (ENC-01, ENC-02).
///
/// # Arguments
/// * `record` - The record.
///
/// # Returns
/// The value.
pub(super) fn to_value(record: &Record) -> Value {
    let kind = record.kind();
    let fields = match record {
        Record::Compartment(declaration) => {
            let backend = declaration.backend.as_str();
            let role = match declaration.role {
                Role::Code => "code",
                Role::Agentic => "agentic",
            };
            let object_format = match declaration.object_format {
                Some(ObjectFormat::Sha1) => string("sha1"),
                Some(ObjectFormat::Sha256) => string("sha256"),
                None => Value::Null,
            };
            vec![
                ("anchor_commits", string_set(&declaration.anchor_commits)),
                ("backend", string(backend)),
                ("object_format", object_format),
                ("record_kind", string(kind.as_str())),
                (
                    "registry",
                    entity_id_value(&declaration.registry, "artifact"),
                ),
                ("role", string(role)),
                ("schema_version", Value::Int(1)),
            ]
        }
        Record::LogicalChange(change) => {
            let mut fields = common(kind, &change.change_id);
            fields.extend([
                (
                    "entity_state",
                    entity_state_value(&change.entity_state, "artifact"),
                ),
                (
                    "planned_base",
                    change
                        .planned_base
                        .as_deref()
                        .map_or(Value::Null, commits_value),
                ),
                (
                    "source_repository",
                    change
                        .source_repository
                        .as_ref()
                        .map_or(Value::Null, source_value),
                ),
                ("supersedes", record_refs_value(&change.supersedes)),
            ]);
            fields
        }
        Record::PlannedFor(link) => {
            let mut fields = common(kind, &link.change_id);
            fields.extend([
                ("active", Value::Bool(link.active)),
                ("declaration", record_ref_value(&link.declaration)),
                ("issue", entity_id_value(&link.issue, "task")),
                ("issue_state", entity_state_value(&link.issue_state, "task")),
                ("relation_id", string(&link.relation_id)),
                ("role", string("planned_for")),
                ("supersedes", record_refs_value(&link.supersedes)),
                ("versions", Value::Array(Vec::new())),
            ]);
            fields
        }
        Record::ChangeVersion(version) => {
            let mut fields = common(kind, &version.change_id);
            fields.extend([
                ("actual_parents", commits_value(&version.actual_parents)),
                ("commit", commit_value(&version.commit)),
                ("external_change", Value::Null),
                (
                    "resolution",
                    optional_ref_value(version.resolution.as_ref()),
                ),
                ("supersedes", record_refs_value(&version.supersedes)),
            ]);
            fields
        }
        Record::ChangePoint(point) => {
            let mut fields = common(kind, &point.change_id);
            fields.extend([
                ("active", Value::Bool(point.active)),
                (
                    "members",
                    sorted(point.members.iter().map(member_value).collect()),
                ),
                ("relation_id", string(&point.relation_id)),
                ("supersedes", record_refs_value(&point.supersedes)),
            ]);
            fields
        }
        Record::Implements(link) => {
            let mut fields = common(kind, &link.change_id);
            fields.extend([
                ("active", Value::Bool(link.active)),
                ("declaration", Value::Null),
                ("issue", entity_id_value(&link.issue, "task")),
                ("issue_state", entity_state_value(&link.issue_state, "task")),
                ("relation_id", string(&link.relation_id)),
                ("role", string("implements")),
                ("supersedes", record_refs_value(&link.supersedes)),
                ("versions", record_refs_value(&link.versions)),
            ]);
            fields
        }
        Record::ChangeDone(done) => {
            let mut fields = common(kind, &done.change_id);
            fields.extend([
                ("supersedes", Value::Array(Vec::new())),
                ("versions", record_refs_value(&done.versions)),
            ]);
            fields
        }
    };
    object_value(fields)
}
