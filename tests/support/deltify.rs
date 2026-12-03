//! Store old versions as Fossil deltas, as `content_deltify` of Fossil does at a commit.
//!
//! A model of the writer, in plain SQL. [`undeltify_all`] stores every artifact in full
//! again, and [`deltify_history`] then replays the calls of `fossil commit` for each
//! check-in, so that a test can compare what `gos v commit` stored with this model.
//!
//! ## Recommendations
//! Keep each rule of `content_deltify` here: the floor of 50 bytes, no private source
//! under a public target, the loop check and the rule of 75 percent.
use libsql::{Connection, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// Run one async body on a plain connection to the repository, in one transaction.
/// # Arguments
/// * `path` - The repository file.
/// * `body` - The work on the connection.
/// # Returns
/// The result of the body.
fn with_connection<T>(path: &Path, body: impl AsyncFnOnce(&Connection) -> T) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute("BEGIN IMMEDIATE", ()).await.unwrap();
            let result = body(&connection).await;
            connection.execute("COMMIT", ()).await.unwrap();
            result
        })
}

/// Read the rows of one query.
/// # Arguments
/// * `connection` - The open connection.
/// * `sql` - The query.
/// * `params` - Its bound values.
/// # Returns
/// Each row as its values.
async fn rows(connection: &Connection, sql: &str, params: Vec<Value>) -> Vec<Vec<Value>> {
    let mut rows = connection.query(sql, params).await.unwrap();
    let mut values = Vec::new();
    while let Some(row) = rows.next().await.unwrap() {
        values.push(
            (0..row.column_count())
                .map(|index| row.get_value(index).unwrap())
                .collect(),
        );
    }
    values
}

/// Give the delta source of one RID, as `delta_source_rid` of Fossil.
/// # Arguments
/// * `connection` - The open connection.
/// * `rid` - The artifact.
/// # Returns
/// The source RID, or `None` for a full artifact.
async fn source_of(connection: &Connection, rid: i64) -> Option<i64> {
    match rows(
        connection,
        "SELECT srcid FROM delta WHERE rid=?1",
        vec![Value::Integer(rid)],
    )
    .await
    .as_slice()
    {
        [row] => row[0].as_integer().copied(),
        _ => None,
    }
}

/// Rebuild the bytes of one artifact from its chain, as `content_get` of Fossil.
/// # Arguments
/// * `connection` - The open connection.
/// * `rid` - The artifact.
/// # Returns
/// Its full bytes.
async fn content(connection: &Connection, rid: i64) -> Vec<u8> {
    let mut chain = vec![rid];
    while let Some(source) = source_of(connection, *chain.last().unwrap()).await {
        chain.push(source);
    }
    let mut output = Vec::new();
    for (index, rid) in chain.iter().rev().enumerate() {
        let row = rows(
            connection,
            "SELECT content FROM blob WHERE rid=?1",
            vec![Value::Integer(*rid)],
        )
        .await;
        let Value::Blob(packed) = &row[0][0] else {
            panic!("no envelope for RID {rid}");
        };
        let unpacked = match gossil::compression::unpack(packed, i32::MAX as usize).unwrap() {
            gossil::compression::Unpacked::Bytes(bytes) => bytes,
            gossil::compression::Unpacked::NoPayload => panic!("empty envelope"),
        };
        output = if index == 0 {
            unpacked
        } else {
            gossil::delta::apply(&output, &unpacked, gossil::delta::Limits::default()).unwrap()
        };
    }
    output
}

/// Tell whether one RID is private.
/// # Arguments
/// * `connection` - The open connection.
/// * `rid` - The artifact.
/// # Returns
/// True when `private` holds the RID.
async fn private(connection: &Connection, rid: i64) -> bool {
    !rows(
        connection,
        "SELECT 1 FROM private WHERE rid=?1",
        vec![Value::Integer(rid)],
    )
    .await
    .is_empty()
}

/// Store one artifact in full again, as `content_undelta` of Fossil.
/// # Arguments
/// * `connection` - The open connection.
/// * `rid` - The artifact.
async fn undelta(connection: &Connection, rid: i64) {
    if source_of(connection, rid).await.is_none() {
        return;
    }
    let bytes = content(connection, rid).await;
    connection
        .execute(
            "UPDATE blob SET content=?1,size=?2 WHERE rid=?3",
            vec![
                Value::Blob(gossil::compression::pack(&bytes, -1).unwrap()),
                Value::Integer(bytes.len() as i64),
                Value::Integer(rid),
            ],
        )
        .await
        .unwrap();
    connection
        .execute("DELETE FROM delta WHERE rid=?1", vec![Value::Integer(rid)])
        .await
        .unwrap();
}

/// Store `rid` as a delta against `source`, with the rules of `content_deltify` of Fossil.
///
/// The target must not be a delta yet. Both must hold 50 bytes or more. A public
/// target takes no private source. When the target is an ancestor of the source in
/// the delta graph, the source is stored in full and no delta is made, so no loop
/// forms. The delta must be smaller than 75 percent of the target.
/// # Arguments
/// * `connection` - The open connection.
/// * `rid` - The target.
/// * `source` - The source.
/// # Returns
/// True when the target became a delta.
async fn content_deltify(connection: &Connection, rid: i64, source: i64) -> bool {
    if rid == source || source_of(connection, rid).await.is_some() {
        return false;
    }
    let target = content(connection, rid).await;
    if target.len() < 50 {
        return false;
    }
    if private(connection, source).await && !private(connection, rid).await {
        return false;
    }
    let mut ancestor = source;
    while let Some(next) = source_of(connection, ancestor).await {
        if next == rid {
            // Fossil stores the source in full and makes no delta in this call.
            undelta(connection, source).await;
            return false;
        }
        ancestor = next;
    }
    let base = content(connection, source).await;
    if base.len() < 50 {
        return false;
    }
    let delta = gossil::delta::create(&base, &target).unwrap();
    if delta.len() as f64 >= target.len() as f64 * 0.75 {
        return false;
    }
    connection
        .execute(
            "UPDATE blob SET content=?1 WHERE rid=?2",
            vec![
                Value::Blob(gossil::compression::pack(&delta, -1).unwrap()),
                Value::Integer(rid),
            ],
        )
        .await
        .unwrap();
    connection
        .execute(
            "REPLACE INTO delta(rid,srcid) VALUES(?1,?2)",
            vec![Value::Integer(rid), Value::Integer(source)],
        )
        .await
        .unwrap();
    true
}

/// Replay the deltification of each commit of the history, in commit order.
///
/// For each check-in, `commit_cmd` of Fossil stores the previous version of each
/// changed file as a delta against its new version. Then `manifest_crosslink` tries
/// the primary parent manifest, each changed file again and each merge parent. The
/// public shared root takes no private source, so it stays full. The model visits the
/// files in the order of their names, where Fossil first visits the rows of its
/// checkout; the two orders differ only for files that share an old version.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// The count of new delta rows.
pub fn deltify_history(path: &Path) -> usize {
    with_connection(path, async |connection| {
        let checkins = rows(
            connection,
            "SELECT objid FROM event WHERE type='ci' ORDER BY mtime,objid",
            vec![],
        )
        .await;
        for checkin in checkins {
            let checkin = *checkin[0].as_integer().unwrap();
            let files: Vec<(i64, i64)> = rows(
                connection,
                "SELECT m.pid,m.fid FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE m.mid=?1 AND m.pid>0 AND m.fid>0 AND m.isaux=0 ORDER BY f.name",
                vec![Value::Integer(checkin)],
            )
            .await
            .into_iter()
            .map(|pair| (*pair[0].as_integer().unwrap(), *pair[1].as_integer().unwrap()))
            .collect();
            for (old, new) in &files {
                content_deltify(connection, *old, *new).await;
            }
            let parents = rows(
                connection,
                "SELECT pid FROM plink WHERE cid=?1 ORDER BY isprim DESC",
                vec![Value::Integer(checkin)],
            )
            .await;
            let parents: Vec<i64> = parents
                .iter()
                .map(|row| *row[0].as_integer().unwrap())
                .collect();
            if let Some(primary) = parents.first() {
                content_deltify(connection, *primary, checkin).await;
            }
            for (old, new) in &files {
                content_deltify(connection, *old, *new).await;
            }
            for merge in parents.iter().skip(1) {
                content_deltify(connection, *merge, checkin).await;
            }
        }
        rows(connection, "SELECT count(*) FROM delta", vec![]).await[0][0]
            .as_integer()
            .map(|count| *count as usize)
            .unwrap()
    })
}

/// Store every artifact in full again, and empty the `delta` table.
/// # Arguments
/// * `path` - The repository file.
pub fn undeltify_all(path: &Path) {
    let all = contents(path);
    with_connection(path, async |connection| {
        for (name, bytes) in all {
            connection
                .execute(
                    "UPDATE blob SET content=?1 WHERE uuid=?2",
                    vec![
                        Value::Blob(gossil::compression::pack(&bytes, -1).unwrap()),
                        Value::Text(name),
                    ],
                )
                .await
                .unwrap();
        }
        connection.execute("DELETE FROM delta", ()).await.unwrap();
    });
}

/// The delta source of each artifact stored as a delta, both by native name.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// The name of each target and the name of its source.
pub fn shape(path: &Path) -> BTreeMap<String, String> {
    with_connection(path, async |connection| {
        rows(
            connection,
            "SELECT t.uuid,s.uuid FROM delta d JOIN blob t ON t.rid=d.rid JOIN blob s ON s.rid=d.srcid",
            vec![],
        )
        .await
        .into_iter()
        .map(|row| {
            (
                row[0].as_text().unwrap().clone(),
                row[1].as_text().unwrap().clone(),
            )
        })
        .collect()
    })
}

/// Store one artifact as a delta against another, with the rules of Fossil.
/// # Arguments
/// * `path` - The repository file.
/// * `rid` - The target.
/// * `source` - The source.
/// # Returns
/// True when the target became a delta.
pub fn deltify_pair(path: &Path, rid: i64, source: i64) -> bool {
    with_connection(path, async |connection| {
        content_deltify(connection, rid, source).await
    })
}

/// Give the full bytes of every artifact, by native name, through their chains.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// The bytes of each artifact, by name.
pub fn contents(path: &Path) -> BTreeMap<String, Vec<u8>> {
    with_connection(path, async |connection| {
        let mut all = BTreeMap::new();
        for row in rows(connection, "SELECT rid,uuid FROM blob ORDER BY rid", vec![]).await {
            let (Value::Integer(rid), Value::Text(name)) = (&row[0], &row[1]) else {
                panic!("malformed blob row");
            };
            all.insert(name.clone(), content(connection, *rid).await);
        }
        all
    })
}
