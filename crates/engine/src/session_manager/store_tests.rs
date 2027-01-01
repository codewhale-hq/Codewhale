use super::cold_store::{COLD_GUARD_ID, COLD_SUFFIX, cold_documents};
use super::faults::KILL_ENV;
use super::metadata_index::{INDEX_BATCH, INDEX_DIR, INDEX_MIN_DOCUMENTS, MetadataIndex};
use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const STORE_ENV: &str = "CODEWHALE_TEST_STORE";
const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn apply() -> CompactOptions {
    CompactOptions {
        apply: true,
        min_idle: WEEK,
        budget: Duration::from_secs(120),
    }
}

fn document(index: usize, archived: bool, idle_days: i64) -> serde_json::Value {
    let updated = Utc::now() - chrono::Duration::days(idle_days) - chrono::Duration::seconds(5);
    let body = format!("line {index} of the saved output\n").repeat(40);
    serde_json::json!({
        "schema_version": 1,
        "metadata": {
            "id": format!("session-{index:04}"),
            "title": format!("Saved work {index}"),
            "created_at": updated - chrono::Duration::hours(1),
            "updated_at": updated,
            "message_count": 2,
            "total_tokens": 7,
            "model": "model-a",
            "workspace": "/repo",
            "archived": archived,
        },
        "messages": [
            {"role": "user", "content": [{"type": "text", "text": "hello"}]},
            {"role": "assistant", "content": [{"type": "text", "text": body}]}
        ],
        "system_prompt": null,
    })
}

fn put(dir: &Path, value: &serde_json::Value) -> PathBuf {
    let path = dir.join(format!(
        "{}.json",
        value["metadata"]["id"].as_str().unwrap()
    ));
    write_atomic(&path, value.to_string().as_bytes()).unwrap();
    path
}

fn store(count: usize) -> (tempfile::TempDir, SessionManager) {
    let root = tempfile::tempdir().unwrap();
    let manager = SessionManager::new(root.path().join("sessions")).unwrap();
    for index in 0..count {
        put(
            manager.sessions_dir(),
            &document(index, index % 2 == 0, 10 + index as i64),
        );
    }
    (root, manager)
}

fn hashes(dir: &Path) -> BTreeMap<String, String> {
    stored_documents(dir)
        .unwrap()
        .into_iter()
        .map(|document| {
            let hash = SessionManager::hash_session_record(&document.path)
                .unwrap()
                .unwrap();
            (document.id, hash)
        })
        .collect()
}

fn flat_hashes(dir: &Path) -> BTreeMap<String, String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| SessionManager::is_session_document(path))
        .map(|path| {
            (
                path.file_stem().unwrap().to_str().unwrap().to_owned(),
                codewhale_runtime::hashing::sha256_hex(fs::read(&path).unwrap()),
            )
        })
        .collect()
}

fn listed(manager: &SessionManager) -> Vec<String> {
    manager
        .list_sessions()
        .unwrap()
        .iter()
        .map(|metadata| serde_json::to_string(metadata).unwrap())
        .collect()
}

fn without_index(manager: &SessionManager) -> Vec<String> {
    let plain = SessionManager::open_read_only(manager.sessions_dir().to_path_buf())
        .unwrap()
        .unwrap();
    listed(&plain)
}

fn index_db(manager: &SessionManager) -> PathBuf {
    manager
        .sessions_dir()
        .join(INDEX_DIR)
        .join("metadata-v1.sqlite3")
}

#[test]
fn compaction_keeps_preexisting_session_ids_and_their_checkpoints() {
    let (_root, manager) = store(1);
    let dir = manager.sessions_dir();
    let checks = dir.join("checkpoints");
    fs::create_dir_all(&checks).unwrap();
    let mut legacy = document(10, false, 8);
    for id in ["archived", "xz-cold-sessions"] {
        legacy["metadata"]["id"] = id.into();
        put(dir, &legacy);
        put(&checks, &legacy);
    }
    let output = dir.join("archived/artifacts/note.txt");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(&output, "kept").unwrap();
    let before = flat_hashes(dir);
    let check_before = flat_hashes(&checks);
    let compact = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(compact.changed, 1, "{compact:?}");
    assert_eq!(manager.list_checkpoints().unwrap().len(), 2);
    let guard = checks.join(format!("{COLD_GUARD_ID}.json"));
    assert!(SessionManager::is_session_document(&guard));
    assert!(is_cold_guard(&guard));
    assert!(manager.clear_session_checkpoint(COLD_GUARD_ID).is_err());
    assert!(guard.is_file());
    for id in ["archived", "xz-cold-sessions"] {
        assert_eq!(manager.load_session_metadata_by_id(id).unwrap().id, id);
        let saved = manager.load_session_checkpoint(id).unwrap().unwrap();
        assert_eq!(saved.metadata.id, id);
    }
    let restore = manager.restore_compacted_sessions(true, || false).unwrap();
    assert_eq!(restore.changed, 1, "{restore:?}");
    assert_eq!(flat_hashes(dir), before);
    assert_eq!(flat_hashes(&checks), check_before);
    assert_eq!(fs::read_to_string(&output).unwrap(), "kept");
}

#[test]
fn existing_session_with_the_marker_name_still_owns_its_checkpoint() {
    let (_root, manager) = store(1);
    let dir = manager.sessions_dir();
    let mut legacy = document(42, false, 2);
    legacy["metadata"]["id"] = COLD_GUARD_ID.into();
    put(dir, &legacy);
    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!((report.changed, report.failed.len()), (0, 1));
    let checks = dir.join("checkpoints");
    fs::create_dir_all(&checks).unwrap();
    let checkpoint = put(&checks, &legacy);
    let original = fs::read(&checkpoint).unwrap();
    assert!(!is_cold_guard(&checkpoint));
    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!((report.changed, report.failed.len()), (0, 1));
    let loaded = manager
        .load_session_checkpoint(COLD_GUARD_ID)
        .unwrap()
        .unwrap();
    assert_eq!(loaded.metadata.id, COLD_GUARD_ID);
    assert_eq!(fs::read(&checkpoint).unwrap(), original);
}

#[test]
fn compaction_never_replaces_or_retires_an_unrecognized_record() {
    let (_root, manager) = store(1);
    let dir = manager.sessions_dir();
    let checks = dir.join("checkpoints");
    fs::create_dir_all(&checks).unwrap();
    let path = checks.join(format!("{COLD_GUARD_ID}.json"));
    let original = flat_hashes(dir);
    for bytes in [
        document(8, false, 2).to_string(),
        serde_json::json!({
            "format": "other",
            "schema_version": 1_000_000,
            "notice": "",
            "clipboard_images": [],
        })
        .to_string(),
    ] {
        fs::write(&path, &bytes).unwrap();
        let report = manager.compact_sessions(&apply(), || false).unwrap();
        assert_eq!((report.changed, report.failed.len()), (0, 1));
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        assert!(super::cold_store::retire_guard_if_empty(dir).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        assert_eq!(flat_hashes(dir), original);
    }
}

#[cfg(unix)]
#[test]
fn compaction_does_not_write_a_guard_in_a_linked_checkpoint_directory() {
    let (_root, manager) = store(1);
    let outside = tempfile::tempdir().unwrap();
    let dir = manager.sessions_dir();
    let checks = dir.join("checkpoints");
    if checks.exists() {
        fs::remove_dir(&checks).unwrap();
    }
    std::os::unix::fs::symlink(outside.path(), checks).unwrap();
    let original = flat_hashes(dir);
    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!((report.changed, report.failed.len()), (0, 1));
    assert_eq!(flat_hashes(dir), original);
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

fn cost_record(index: usize) -> crate::cost_status::RuntimeUsageRecord {
    use crate::cost_status::{EffectiveRouteEnvelope, EffectiveRouteUsage, RuntimeUsageRecord};

    RuntimeUsageRecord::legacy(
        format!("test-source-{index}"),
        EffectiveRouteUsage {
            route: EffectiveRouteEnvelope::capture(
                None,
                ProviderKind::Deepseek,
                "deepseek",
                "deepseek-v4-flash",
                Some(codewhale_config::descriptors::defaults::DEFAULT_DEEPSEEK_BASE_URL),
                Utc::now(),
            ),
            usage: codewhale_models::Usage {
                input_tokens: 1,
                ..Default::default()
            },
        },
    )
}

#[test]
fn browsing_large_cost_headers_keeps_accounting_at_the_source() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    let dir = manager.sessions_dir();
    let id = "session-0005";
    let mut saved = document(5, false, 15);
    let mut cost = SessionCostSnapshot::default();
    let first = cost_record(0);
    cost.project_usage_record(&first).unwrap();
    for source in 1..160 {
        cost.project_usage_record(&cost_record(source)).unwrap();
        assert_eq!(metadata_index::needs_hydration(&cost), source >= 64);
    }
    assert!(serde_json::to_vec(&cost).unwrap().len() > 64 * 1024);
    saved["schema_version"] = CURRENT_SESSION_SCHEMA_VERSION.into();
    saved["metadata"]["cost"] = serde_json::to_value(&cost).unwrap();
    put(dir, &saved);
    let before = flat_hashes(dir);
    for _ in 0..2 {
        let (headers, recovery, warning) = manager.list_session_headers().unwrap();
        assert!(warning.is_none() && recovery.is_empty());
        let header = headers.iter().find(|row| row.id == id).unwrap();
        assert_eq!(header.title, "Saved work 5");
        assert_eq!(header.cost.unpriced_turns, cost.unpriced_turns);
        assert_eq!(header.cost.priced_turns, cost.priced_turns);
        assert_eq!(header.cost.route_receipts, cost.route_receipts);
        assert!(header.cost.accounted_usage_sources.is_empty());
        assert!(header.cost.usage_source_fingerprints.is_empty());
    }
    let rows = MetadataIndex::open(dir).unwrap().rows().unwrap();
    assert!(rows["session-0005.json"].header_only);
    assert!(!rows["session-0006.json"].header_only);
    let cached = rows["session-0005.json"].decode(id).unwrap();
    assert!(serde_json::to_vec(&cached).unwrap().len() < 4096);
    assert_eq!(listed(&manager), without_index(&manager));
    assert_eq!(
        manager
            .hydrate_session_metadata(id)
            .unwrap()
            .cost
            .accounted_usage_sources
            .len(),
        160
    );
    assert_eq!(flat_hashes(dir), before);

    manager
        .persist_late_runtime_usage(id, "same", &first)
        .unwrap();
    manager
        .persist_late_runtime_usage(id, "new", &cost_record(200))
        .unwrap();
    manager
        .persist_late_runtime_usage("session-0006", "new", &cost_record(201))
        .unwrap();
    let (headers, _, _) = crate::session_visibility::visible_session_headers(&manager).unwrap();
    let (complete, _, _) =
        crate::session_visibility::visible_sessions_with_recovery(&manager).unwrap();
    assert!(
        headers
            .iter()
            .map(format_session_line)
            .eq(complete.iter().map(format_session_line))
    );
    for _ in 0..2 {
        let hydrated = manager.hydrate_session_metadata(id).unwrap();
        assert_eq!(hydrated.total_tokens, 8);
        let (full, _, warning) = manager.list_sessions_with_recovery().unwrap();
        assert!(warning.is_none());
        let full = full.iter().find(|row| row.id == id).unwrap();
        assert_eq!(full.total_tokens, hydrated.total_tokens);
        assert_eq!(full.cost.accounted_usage_sources.len(), 161);
        assert!(
            full.cost
                .accounted_usage_sources
                .keys()
                .eq(hydrated.cost.accounted_usage_sources.keys())
        );
        assert_eq!(full.cost.priced_turns, hydrated.cost.priced_turns);
        assert_eq!(full.cost.unpriced_turns, hydrated.cost.unpriced_turns);
    }
}

#[test]
fn recovery_headers_trim_ledgers_after_merging_saved_and_checkpoint_only_sessions() {
    let (_root, manager) = store(1);
    let mut cost = SessionCostSnapshot::default();
    for source in 0..65 {
        cost.project_usage_record(&cost_record(source)).unwrap();
    }
    fs::create_dir_all(manager.checkpoints_dir()).unwrap();
    for index in 0..2 {
        let mut checkpoint = document(index, false, 0);
        checkpoint["schema_version"] = CURRENT_SESSION_SCHEMA_VERSION.into();
        checkpoint["metadata"]["total_tokens"] = 65.into();
        checkpoint["metadata"]["cost"] = serde_json::to_value(&cost).unwrap();
        put(&manager.checkpoints_dir(), &checkpoint);
    }
    let (headers, recovery, warning) = manager.list_session_headers().unwrap();
    assert!(warning.is_none());
    assert_eq!(headers.len(), 2);
    assert_eq!(recovery.len(), 2);
    for header in headers {
        assert!(recovery.contains(&header.id));
        assert_eq!(header.total_tokens, 65);
        assert_eq!(header.cost.priced_turns, cost.priced_turns);
        assert!(header.cost.accounted_usage_sources.is_empty());
        assert!(header.cost.usage_source_fingerprints.is_empty());
    }
    let (complete, ids, warning) = manager.list_sessions_with_recovery().unwrap();
    assert!(warning.is_none());
    assert_eq!(ids, recovery);
    assert_eq!(complete.len(), 2);
    assert!(
        complete
            .iter()
            .all(|row| row.cost.accounted_usage_sources.len() == 65)
    );
}

#[test]
fn compact_index_headers_preserve_full_reads_and_reject_bad_costs() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    let dir = manager.sessions_dir();
    let id = "session-0000";
    let mut saved = document(0, true, 45);
    let mut cost = SessionCostSnapshot::default();
    for index in 0..1500 {
        cost.usage_source_fingerprints
            .insert(crate::cost_status::usage_source_fingerprint(&format!(
                "fingerprint-{index}"
            )));
        assert_eq!(metadata_index::needs_hydration(&cost), index >= 1024);
    }
    saved["metadata"]["cost"] = serde_json::to_value(&cost).unwrap();
    put(dir, &saved);
    let fully_listed = without_index(&manager);
    assert_eq!(listed(&manager), fully_listed);
    assert_eq!(listed(&manager), fully_listed);
    let backfill = manager.backfill_metadata_index(|| false).unwrap();
    assert!(backfill.complete && backfill.unreadable == 0);
    let dry_run = CompactOptions {
        apply: false,
        ..apply()
    };
    let before = manager.compact_sessions(&dry_run, || false).unwrap();
    let set_archived = |from: &str, to: &str| {
        let connection = rusqlite::Connection::open(index_db(&manager)).unwrap();
        assert_eq!(connection.execute(
            "UPDATE sessions SET metadata = replace(metadata, ?1, ?2) WHERE id = 'session-0000'",
            [from, to],
        ).unwrap(), 1);
    };
    set_archived(r#""archived":true"#, r#""archived":false"#);
    let cached = manager.compact_sessions(&dry_run, || false).unwrap();
    assert_eq!(cached.eligible + 1, before.eligible);
    set_archived(r#""archived":false"#, r#""archived":true"#);
    let result = manager.compact_sessions(&apply(), || false).unwrap();
    assert!(result.failed.is_empty());
    assert!(!dir.join("session-0000.json").exists());
    let rows = MetadataIndex::open(dir).unwrap().rows().unwrap();
    assert!(
        rows.iter()
            .any(|(path, row)| path.ends_with(&format!("{id}{COLD_SUFFIX}")) && row.header_only)
    );
    assert_eq!(listed(&manager), fully_listed);
    assert_eq!(
        manager
            .hydrate_session_metadata(id)
            .unwrap()
            .cost
            .usage_source_fingerprints
            .len(),
        1500
    );

    let mut invalid = document(1, false, 11);
    invalid["metadata"]["cost"] = serde_json::json!({"accounted_usage_sources": ["bad"]});
    put(dir, &invalid);
    let (headers, _, warning) = manager.list_session_headers().unwrap();
    assert!(warning.is_some());
    assert!(headers.iter().all(|row| row.id != "session-0001"));
    assert!(manager.list_sessions().is_err());
}

#[test]
fn index_is_used_and_follows_files_changed_by_a_build_that_ignores_it() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS + 6);
    assert_eq!(listed(&manager), without_index(&manager));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&index_db(&manager)), 0o600);
        assert_eq!(mode(index_db(&manager).parent().unwrap()), 0o700);
    }

    let connection = rusqlite::Connection::open(index_db(&manager)).unwrap();
    connection
        .execute(
            "UPDATE sessions SET metadata = replace(metadata, 'Saved work 9', 'From the index') WHERE id = 'session-0009'",
            [],
        )
        .unwrap();
    drop(connection);
    let titles = |manager: &SessionManager| -> Vec<String> {
        manager
            .list_sessions()
            .unwrap()
            .into_iter()
            .map(|metadata| metadata.title)
            .collect()
    };
    assert!(titles(&manager).contains(&"From the index".to_string()));

    let mut changed = document(9, false, 1);
    changed["metadata"]["title"] = "Changed elsewhere".into();
    put(manager.sessions_dir(), &changed);
    fs::remove_file(manager.sessions_dir().join("session-0010.json")).unwrap();
    put(manager.sessions_dir(), &document(900, false, 2));
    assert_eq!(listed(&manager), without_index(&manager));
    assert!(titles(&manager).contains(&"Changed elsewhere".to_string()));
    let rows = MetadataIndex::open(manager.sessions_dir())
        .unwrap()
        .rows()
        .unwrap();
    assert_eq!(rows.len(), INDEX_MIN_DOCUMENTS + 6);
    assert!(!rows.contains_key("session-0010.json"));

    manager.delete_session("session-0012").unwrap();
    let bytes = fs::read(index_db(&manager)).unwrap();
    let wal = fs::read(index_db(&manager).with_extension("sqlite3-wal")).unwrap_or_default();
    for content in [bytes, wal] {
        assert!(
            !content
                .windows(b"Saved work 12".len())
                .any(|window| window == b"Saved work 12")
        );
    }
}

#[test]
fn a_damaged_missing_or_unwritable_index_never_changes_the_listing() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    let expected = without_index(&manager);
    assert_eq!(listed(&manager), expected);

    fs::write(index_db(&manager), b"not a database at all".repeat(400)).unwrap();
    assert_eq!(listed(&manager), expected);
    assert_eq!(listed(&manager), expected);
    assert_eq!(
        MetadataIndex::open(manager.sessions_dir())
            .unwrap()
            .rows()
            .unwrap()
            .len(),
        INDEX_MIN_DOCUMENTS
    );

    let mut bytes = fs::read(index_db(&manager)).unwrap();
    let length = bytes.len();
    bytes[4096..length].fill(0x5a);
    fs::write(index_db(&manager), bytes).unwrap();
    assert!(manager.backfill_metadata_index(|| false).unwrap().complete);
    assert_eq!(listed(&manager), expected);

    fs::remove_dir_all(manager.sessions_dir().join(INDEX_DIR)).unwrap();
    assert_eq!(listed(&manager), expected);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = manager.sessions_dir().join(INDEX_DIR);
        fs::set_permissions(index_db(&manager), fs::Permissions::from_mode(0o400)).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        put(manager.sessions_dir(), &document(901, false, 3));
        assert_eq!(listed(&manager), without_index(&manager));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
}

#[test]
fn backfill_stops_on_request_and_continues_from_its_watermark() {
    let (_root, manager) = store(INDEX_BATCH * 3);
    let indexed_rows = || {
        rusqlite::Connection::open(index_db(&manager))
            .and_then(|connection| {
                connection.query_row("SELECT count(*) FROM sessions", [], |row| {
                    row.get::<_, i64>(0)
                })
            })
            .unwrap_or(0)
    };
    let first = manager
        .backfill_metadata_index(|| indexed_rows() >= 2 * INDEX_BATCH as i64)
        .unwrap();
    assert!(!first.complete);
    assert_eq!(first.indexed, INDEX_BATCH * 2);
    let index = MetadataIndex::open(manager.sessions_dir()).unwrap();
    assert_eq!(index.watermark().as_deref(), Some("session-0127.json"));
    drop(index);
    let second = manager.backfill_metadata_index(|| false).unwrap();
    assert!(second.complete);
    assert_eq!(second.indexed, INDEX_BATCH);
    let third = manager.backfill_metadata_index(|| false).unwrap();
    assert_eq!((third.indexed, third.complete), (0, true));
    assert_eq!(listed(&manager), without_index(&manager));
}

#[test]
fn retention_rereads_a_session_before_removing_it_as_an_empty_stub() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    for index in 0..MAX_EMPTY_SESSION_STUBS + 1 {
        put(
            manager.sessions_dir(),
            &document(500 + index, false, 20 + index as i64),
        );
    }
    manager.list_sessions().unwrap();
    rusqlite::Connection::open(index_db(&manager))
        .unwrap()
        .execute(
            "UPDATE sessions SET metadata = json_set(metadata, '$.title', ?1, '$.message_count', 0) WHERE id >= 'session-0500'",
            [DEFAULT_SESSION_TITLE],
        )
        .unwrap();
    let before = hashes(manager.sessions_dir());
    manager.cleanup_old_sessions().unwrap();
    let after = hashes(manager.sessions_dir());
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
}

#[test]
fn compacted_sessions_behave_like_plain_ones_and_restore_byte_for_byte() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS + 10);
    let dir = manager.sessions_dir().to_path_buf();
    let original = flat_hashes(&dir);
    let attributes = fs::metadata(dir.join("session-0004.json")).unwrap();
    let before = listed(&manager);
    let snapshot =
        serde_json::to_string(&manager.load_session_snapshot("session-0004").unwrap()).unwrap();
    let observation = manager
        .capture_session_write_source("session-0004")
        .unwrap();

    let plan = manager
        .compact_sessions(
            &CompactOptions {
                apply: false,
                ..apply()
            },
            || false,
        )
        .unwrap();
    assert_eq!(plan.eligible, original.len() / 2);
    assert!(plan.estimated_bytes.unwrap() < plan.eligible_bytes);
    assert_eq!(flat_hashes(&dir), original);

    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(report.changed, original.len() / 2);
    assert!(report.failed.is_empty() && report.in_use.is_empty());
    assert!(report.bytes_after < report.bytes_before);
    assert!(!dir.join("session-0004.json").exists());
    let created = manager
        .load_session_metadata_by_id("session-0004")
        .unwrap()
        .created_at;
    let cold = dir
        .join(COLD_SESSIONS_DIR)
        .join(created.format("%Y/%m/%d").to_string())
        .join(format!("session-0004{COLD_SUFFIX}"));
    assert_eq!(
        fs::metadata(&cold).unwrap().modified().unwrap(),
        attributes.modified().unwrap()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(
            fs::metadata(&cold).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    assert_eq!(hashes(&dir), original);
    assert_eq!(listed(&manager), before);
    assert_eq!(without_index(&manager), before);
    assert_eq!(manager.saved_session_count().unwrap(), original.len());
    assert!(manager.session_document_exists("session-0004"));
    assert_eq!(
        manager.resolve_session_id_prefix("session-0004").unwrap(),
        "session-0004"
    );
    assert_eq!(manager.search_sessions("saved work 4").unwrap().len(), 11);
    assert_eq!(
        serde_json::to_string(&manager.load_session_snapshot("session-0004").unwrap()).unwrap(),
        snapshot
    );
    assert_eq!(
        serde_json::to_string(
            &manager
                .load_session_snapshot_bounded(
                    "session-0004",
                    codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES
                )
                .unwrap()
        )
        .unwrap(),
        snapshot
    );
    assert!(
        manager
            .inspect_session_snapshot_bounded("session-0004", 64)
            .is_err()
    );
    assert_eq!(
        manager
            .capture_session_write_source("session-0004")
            .unwrap()
            .observation()
            .unwrap(),
        observation.observation().unwrap()
    );
    assert!(manager.owns_session_path("session-0004", &cold));
    assert!(
        manager.list_checkpoints().unwrap().is_empty(),
        "the guard is not a checkpoint"
    );
    assert!(manager.catalog_with_recovery(true).unwrap().2.is_none());
    let again = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!((again.eligible, again.changed), (0, 0));

    let preview = manager.restore_compacted_sessions(false, || false).unwrap();
    assert_eq!(preview.eligible, original.len() / 2);
    let restored = manager.restore_compacted_sessions(true, || false).unwrap();
    assert_eq!(restored.changed, original.len() / 2);
    assert_eq!(flat_hashes(&dir), original);
    assert_eq!(
        fs::metadata(dir.join("session-0004.json"))
            .unwrap()
            .modified()
            .unwrap(),
        attributes.modified().unwrap()
    );
    assert!(!dir.join(COLD_SESSIONS_DIR).exists());
    assert!(
        !dir.join("checkpoints")
            .join(format!("{COLD_GUARD_ID}.json"))
            .exists()
    );
    assert_eq!(listed(&manager), before);
}

#[test]
fn changing_or_deleting_a_compacted_session_leaves_one_current_copy() {
    let (_root, manager) = store(6);
    let dir = manager.sessions_dir().to_path_buf();
    manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(cold_documents(&dir).unwrap().len(), 3);

    let renamed = manager
        .rename_session("session-0000", "New name", SessionMutator::External)
        .unwrap();
    assert_eq!(
        (renamed.id.as_str(), renamed.archived),
        ("session-0000", true)
    );
    assert!(dir.join("session-0000.json").is_file());
    assert_eq!(cold_documents(&dir).unwrap().len(), 2);
    assert_eq!(
        manager
            .load_session_metadata_by_id("session-0000")
            .unwrap()
            .title,
        "New name"
    );

    let resumed = manager.attach_session("session-0002").unwrap().0;
    assert_eq!(resumed.session.messages.len(), 2);
    manager.delete_session("session-0002").unwrap();
    assert!(manager.load_session("session-0002").is_err());
    assert_eq!(cold_documents(&dir).unwrap().len(), 1);

    let mut newer = document(4, true, 9);
    newer["metadata"]["title"] = "Written by an older build".into();
    put(&dir, &newer);
    assert_eq!(
        manager
            .load_session_metadata_by_id("session-0004")
            .unwrap()
            .title,
        "Written by an older build"
    );
    assert_eq!(manager.list_sessions().unwrap().len(), 5);
    manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(
        manager
            .load_session_metadata_by_id("session-0004")
            .unwrap()
            .title,
        "Written by an older build"
    );
    let aside: Vec<_> = fs::read_dir(dir.join(crate::session_reconcile::SET_ASIDE_DIR))
        .unwrap()
        .collect();
    assert_eq!(aside.len(), 1, "the differing copy is kept, not deleted");
    assert!(manager.validated_session_id(COLD_SESSIONS_DIR).is_err());

    let mut stale = document(4, false, 400);
    stale["metadata"]["title"] = "Old copy brought back by an older build".into();
    put(&dir, &stale);
    manager.backfill_metadata_index(|| false).unwrap();
    assert_eq!(
        manager
            .load_session_metadata_by_id("session-0004")
            .unwrap()
            .title,
        "Written by an older build"
    );
    let legacy = tempfile::tempdir().unwrap();
    put(legacy.path(), &stale);
    put(legacy.path(), &document(44, false, 400));
    let compacted = cold_documents(&dir)
        .unwrap()
        .into_iter()
        .filter_map(|document| document.logical_path.file_name().map(ToOwned::to_owned))
        .collect();
    assert_eq!(
        copy_missing_dir_entries(legacy.path(), &dir, &compacted).unwrap(),
        1
    );
    assert!(!dir.join("session-0004.json").exists());
}

#[test]
fn sessions_that_are_recent_open_or_recovering_stay_plain() {
    let (_root, manager) = store(2);
    let dir = manager.sessions_dir().to_path_buf();
    put(&dir, &document(10, true, 3));
    put(&dir, &document(11, false, 30));
    put(&dir, &document(12, true, 30));
    put(&dir, &document(13, true, 30));
    fs::create_dir_all(dir.join("checkpoints")).unwrap();
    fs::copy(
        dir.join("session-0013.json"),
        dir.join("checkpoints/session-0013.json"),
    )
    .unwrap();
    let held = manager.hold_live_lease_elsewhere("session-0012");
    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(report.changed, 1);
    assert_eq!(report.in_use, vec!["session-0012".to_string()]);
    let cold: Vec<_> = cold_documents(&dir)
        .unwrap()
        .into_iter()
        .map(|document| document.id)
        .collect();
    assert_eq!(cold, vec!["session-0000".to_string()]);
    drop(held);
    let stopped = manager.compact_sessions(&apply(), || true).unwrap();
    assert!(stopped.stopped && stopped.changed == 0);
    let spent = manager
        .compact_sessions(
            &CompactOptions {
                budget: Duration::ZERO,
                ..apply()
            },
            || false,
        )
        .unwrap();
    assert!(spent.budget_reached && spent.changed == 0);
}

#[test]
fn compacted_sessions_keep_their_artifacts_images_and_secret_cleanup() {
    let (root, manager) = store(1);
    let dir = manager.sessions_dir().to_path_buf();
    let token = "sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdefghij";
    let mut saved = document(0, true, 40);
    saved["messages"][1]["content"] = serde_json::json!([
        {"type": "text", "text": "see clipboard-1111.png and session-0777"},
    ]);
    saved["messages"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "call", "content": format!("token {token}")}
        ]}));
    put(&dir, &saved);
    for id in ["session-0000", "session-0777", "session-0888"] {
        fs::create_dir_all(dir.join(id).join("artifacts")).unwrap();
        fs::write(dir.join(id).join("artifacts/out.txt"), b"output").unwrap();
    }
    manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(cold_documents(&dir).unwrap().len(), 1);
    let guard = fs::read_to_string(
        dir.join("checkpoints")
            .join(format!("{COLD_GUARD_ID}.json")),
    )
    .unwrap();
    assert!(guard.contains("clipboard-1111.png"));

    let options = crate::session_reconcile::ReconcileOptions {
        artifact_idle: Duration::ZERO,
        ..crate::session_reconcile::ReconcileOptions::default()
    };
    let summary = crate::session_reconcile::reconcile(&manager, &options).unwrap();
    assert!(summary.errors.is_empty(), "{:?}", summary.errors);
    assert!(dir.join("session-0000/artifacts/out.txt").is_file());
    assert!(dir.join("session-0777/artifacts/out.txt").is_file());
    assert!(!dir.join("session-0888").exists());

    let images = root.path().join("clipboard-images");
    fs::create_dir_all(&images).unwrap();
    fs::write(images.join("clipboard-1111.png"), b"1").unwrap();
    fs::write(images.join("clipboard-2222.png"), b"2").unwrap();
    let pruned = crate::session_image_prune::prune_clipboard_images(
        &images,
        std::slice::from_ref(&dir),
        Duration::ZERO,
        true,
    );
    assert!(pruned.unreadable.is_empty());
    assert!(images.join("clipboard-1111.png").exists());
    assert!(!images.join("clipboard-2222.png").exists());

    let files = crate::session_secret_scrub::session_files(
        &dir,
        &root.path().join("standalone"),
        &mut Vec::new(),
    );
    let found = crate::session_secret_scrub::scrub_files(&files, None, &[]).unwrap();
    assert_eq!(found.flagged_files.len(), 1);
    crate::session_secret_scrub::scrub_files(&files, Some(&manager), &[]).unwrap();
    assert!(cold_documents(&dir).unwrap().is_empty());
    assert!(
        !fs::read_to_string(dir.join("session-0000.json"))
            .unwrap()
            .contains(token)
    );
}

fn big_archived(manager: &SessionManager) -> String {
    let mut value = document(70, true, 60);
    value["messages"][1]["content"][0]["text"] = (0..400_000)
        .map(|index: u64| format!("{:x} ", index.wrapping_mul(0x9e37_79b9_7f4a_7c15)))
        .collect::<String>()
        .into();
    put(manager.sessions_dir(), &value);
    "session-0070".to_string()
}

fn staged_files(dir: &Path) -> usize {
    fs::read_dir(
        dir.join(COLD_SESSIONS_DIR)
            .join(super::cold_store::COLD_STAGING_DIR),
    )
    .map_or(0, Iterator::count)
}

fn staged_bytes(dir: &Path) -> u64 {
    fs::read_dir(
        dir.join(COLD_SESSIONS_DIR)
            .join(super::cold_store::COLD_STAGING_DIR),
    )
    .map_or(0, |entries| {
        entries
            .filter_map(|entry| fs::File::open(entry.ok()?.path()).ok()?.metadata().ok())
            .map(|metadata| metadata.len())
            .sum()
    })
}

#[test]
fn compact_preserves_unrelated_files_in_staging() {
    let (_root, manager) = store(4);
    let dir = manager
        .sessions_dir()
        .join(COLD_SESSIONS_DIR)
        .join(super::cold_store::COLD_STAGING_DIR);
    fs::create_dir_all(&dir).unwrap();
    let unrelated = dir.join("keep");
    fs::write(&unrelated, b"unrelated").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&unrelated)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7_200))
        .unwrap();
    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert!(report.changed > 0);
    assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated");
}

#[cfg(unix)]
#[test]
fn compaction_does_not_sweep_through_a_linked_staging_directory() {
    let (root, manager) = store(4);
    let outside = root.path().join("unrelated");
    fs::create_dir_all(&outside).unwrap();
    let keep = outside.join("keep");
    fs::write(&keep, b"original").unwrap();
    fs::File::open(&keep)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(7_200))
        .unwrap();
    let cold = manager.sessions_dir().join(COLD_SESSIONS_DIR);
    fs::create_dir_all(&cold).unwrap();
    std::os::unix::fs::symlink(&outside, cold.join(super::cold_store::COLD_STAGING_DIR)).unwrap();
    let before = flat_hashes(manager.sessions_dir());
    let report = manager.compact_sessions(&apply(), || false);
    assert!(report.is_err() || report.unwrap().changed == 0);
    assert_eq!(fs::read(keep).unwrap(), b"original");
    assert_eq!(flat_hashes(manager.sessions_dir()), before);
}

#[test]
fn stopping_in_the_middle_of_a_file_keeps_every_original() {
    let (_root, manager) = store(4);
    let dir = manager.sessions_dir().to_path_buf();
    let big = big_archived(&manager);
    let original = flat_hashes(&dir);
    let asked_after_stop = AtomicUsize::new(0);
    let partial = AtomicUsize::new(0);
    let report = manager
        .compact_sessions(&apply(), || {
            let written = staged_bytes(&dir);
            if written == 0 && asked_after_stop.load(Ordering::Relaxed) == 0 {
                return false;
            }
            partial.fetch_max(usize::try_from(written).unwrap(), Ordering::Relaxed);
            asked_after_stop.fetch_add(1, Ordering::Relaxed);
            true
        })
        .unwrap();
    assert!(report.stopped);
    assert_eq!((report.changed, report.failed.len()), (0, 0));
    assert!(partial.load(Ordering::Relaxed) > 0, "stopped mid-copy");
    assert!(
        partial.load(Ordering::Relaxed)
            < usize::try_from(fs::metadata(dir.join(format!("{big}.json"))).unwrap().len())
                .unwrap()
                / 4
    );
    assert_eq!(asked_after_stop.load(Ordering::Relaxed), 1);
    assert_eq!(staged_files(&dir), 0);
    assert_eq!(flat_hashes(&dir), original);

    let finished = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(finished.changed, 3);
    assert_eq!(hashes(&dir), original);
}

#[test]
fn cancellation_during_enumeration_never_prunes_a_partial_store() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    assert!(manager.backfill_metadata_index(|| false).unwrap().complete);
    let dir = manager.sessions_dir();
    fs::remove_file(dir.join("session-0000.json")).unwrap();
    let visited = AtomicUsize::new(0);
    let catalog = manager
        .scan_session_records_until(
            |_| {
                visited.fetch_add(1, Ordering::Relaxed);
                true
            },
            catalog::CatalogRead::Headers,
            &|| visited.load(Ordering::Relaxed) >= 3,
        )
        .unwrap();
    assert_eq!(visited.load(Ordering::Relaxed), 3);
    assert!(catalog.records.is_empty() && catalog.failures.is_empty());
    assert!(index_db(&manager).is_file());
    let rows = MetadataIndex::open(dir).unwrap().rows().unwrap();
    assert_eq!(rows.len(), INDEX_MIN_DOCUMENTS);
    assert!(rows.contains_key("session-0000.json"));
    assert_eq!(
        manager.saved_session_count().unwrap(),
        INDEX_MIN_DOCUMENTS - 1
    );
}

#[test]
fn the_archive_walk_observes_cancellation_while_discovering_days() {
    let (_root, manager) = store(12);
    let changed = manager
        .compact_sessions(&apply(), || false)
        .unwrap()
        .changed;
    assert!(changed > 0);
    let polls = AtomicUsize::new(0);
    let result = cold_store::cold_documents_until(manager.sessions_dir(), &|| {
        polls.fetch_add(1, Ordering::Relaxed) >= 4
    });
    assert!(matches!(result, Err(error) if compact::was_stopped(&error)));
    assert_eq!(polls.load(Ordering::Relaxed), 5);
    assert_eq!(
        cold_documents(manager.sessions_dir()).unwrap().len(),
        changed
    );
}

#[test]
fn a_stop_during_the_scan_or_backfill_reads_no_more_files() {
    let (_root, manager) = store(INDEX_BATCH * 2);
    let original = flat_hashes(manager.sessions_dir());
    let asked = AtomicUsize::new(0);
    let report = manager
        .backfill_metadata_index(|| asked.fetch_add(1, Ordering::Relaxed) > INDEX_BATCH * 2 + 10)
        .unwrap();
    assert!(!report.complete);
    assert_eq!(report.indexed, 0);
    let asked = AtomicUsize::new(0);
    let report = manager
        .compact_sessions(&apply(), || {
            asked.fetch_add(1, Ordering::Relaxed) > INDEX_BATCH * 2 + 10
        })
        .unwrap();
    assert!(report.stopped && report.changed == 0);
    assert_eq!(flat_hashes(manager.sessions_dir()), original);
    assert!(manager.backfill_metadata_index(|| false).unwrap().complete);
}

#[cfg(unix)]
#[test]
fn a_failed_write_or_a_linked_date_folder_keeps_the_original() {
    use std::os::unix::fs::PermissionsExt as _;
    let (root, manager) = store(1);
    let dir = manager.sessions_dir().to_path_buf();
    let original = flat_hashes(&dir);
    let created = manager
        .load_session_metadata_by_id("session-0000")
        .unwrap()
        .created_at;

    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::create_dir(dir.join(COLD_SESSIONS_DIR)).unwrap();
    let year = dir
        .join(COLD_SESSIONS_DIR)
        .join(created.format("%Y").to_string());
    std::os::unix::fs::symlink(&outside, &year).unwrap();
    let linked = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!((linked.changed, linked.failed.len()), (0, 1));
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    assert_eq!(flat_hashes(&dir), original);

    fs::remove_file(&year).unwrap();
    fs::create_dir(&year).unwrap();
    fs::set_permissions(&year, fs::Permissions::from_mode(0o500)).unwrap();
    let writable = fs::write(year.join("probe"), b"").is_ok();
    if !writable {
        let refused = manager.compact_sessions(&apply(), || false).unwrap();
        assert_eq!((refused.changed, refused.failed.len()), (0, 1));
        assert_eq!(staged_files(&dir), 0);
        assert_eq!(flat_hashes(&dir), original);
    }
    fs::set_permissions(&year, fs::Permissions::from_mode(0o700)).unwrap();
    let _ = fs::remove_file(year.join("probe"));
    assert_eq!(
        manager
            .compact_sessions(&apply(), || false)
            .unwrap()
            .changed,
        1
    );
    assert_eq!(hashes(&dir), original);
}

#[test]
fn unreadable_files_are_reported_apart_from_failed_compactions() {
    let (_root, manager) = store(2);
    let mut newer = document(50, true, 30);
    newer["schema_version"] = 1_000_000.into();
    put(manager.sessions_dir(), &newer);
    fs::write(manager.sessions_dir().join("session-0051.json"), b"{").unwrap();
    let report = manager.compact_sessions(&apply(), || false).unwrap();
    assert_eq!(report.changed, 1);
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert!(!report.unreadable.is_empty());
    assert!(
        report
            .unreadable
            .iter()
            .any(|(path, _)| path.ends_with("session-0051.json"))
    );
}

#[test]
fn an_index_is_removed_once_the_store_is_small() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    manager.list_sessions().unwrap();
    assert!(index_db(&manager).is_file());
    fs::remove_file(manager.sessions_dir().join("session-0003.json")).unwrap();
    assert_eq!(
        manager.list_sessions().unwrap().len(),
        INDEX_MIN_DOCUMENTS - 1
    );
    assert!(!index_db(&manager).exists());
    manager.compact_sessions(&apply(), || false).unwrap();
    assert!(!index_db(&manager).exists());
}

#[test]
fn every_saved_change_raises_the_revision_and_changes_the_content_hash() {
    let (_root, manager) = store(1);
    let id = "session-0000";
    let version = || manager.session_version(id).unwrap().unwrap();
    let legacy = version();
    assert_eq!(legacy.revision, None);
    assert_eq!(version(), legacy);

    manager
        .rename_session(id, "First", SessionMutator::External)
        .unwrap();
    let first = version();
    assert!(first.revision.is_some());
    assert_ne!(first.content_sha256, legacy.content_sha256);

    let future = first.revision.unwrap() + 1_000_000_000;
    let path = manager.sessions_dir().join("session-0000.json");
    let mut ahead: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    ahead["metadata"]["revision"] = future.into();
    put(manager.sessions_dir(), &ahead);
    manager
        .rename_session(id, "Second", SessionMutator::External)
        .unwrap();
    assert_eq!(version().revision, Some(future + 1));

    let stale = manager.load_session_snapshot(id).unwrap();
    manager
        .rename_session(id, "Third", SessionMutator::External)
        .unwrap();
    let mut stale = stale;
    stale.write_receipt = None;
    manager.save_checkpoint(&stale).unwrap();
    assert_eq!(version().revision, Some(future + 2));
    assert_eq!(
        SessionManager::load_checkpoint_metadata(&manager.validated_checkpoint_path(id).unwrap())
            .unwrap()
            .revision,
        Some(future + 3)
    );
    manager
        .rename_session(id, "Fourth", SessionMutator::External)
        .unwrap();
    assert_eq!(version().revision, Some(future + 4));
    fs::remove_file(manager.validated_checkpoint_path(id).unwrap()).unwrap();

    let plain = version();
    assert_eq!(
        manager
            .compact_sessions(&apply(), || false)
            .unwrap()
            .changed,
        1
    );
    assert_eq!(version(), plain);
    assert!(
        manager
            .session_version("session-missing")
            .unwrap()
            .is_none()
    );
}

#[test]
fn killed_child() {
    let (Ok(step), Some(dir)) = (std::env::var(KILL_ENV), std::env::var_os(STORE_ENV)) else {
        return;
    };
    let manager = SessionManager::new(PathBuf::from(dir)).unwrap();
    if step.starts_with("index") {
        let _ = manager.backfill_metadata_index(|| false);
    } else if step.starts_with("thaw") {
        let _ = manager.restore_compacted_sessions(true, || false);
    } else {
        let _ = manager.compact_sessions(&apply(), || false);
    }
    panic!("{step} was not reached");
}

#[cfg(unix)]
#[test]
fn a_kill_at_any_step_loses_nothing() {
    use std::os::unix::process::ExitStatusExt as _;
    for step in [
        "index-batch",
        "index-committed",
        "index-finish",
        "compressed",
        "verified",
        "guarded",
        "published",
        "removed",
        "thawed",
        "thaw-published",
    ] {
        let (_root, manager) = store(INDEX_MIN_DOCUMENTS + 4);
        let dir = manager.sessions_dir().to_path_buf();
        let original = flat_hashes(&dir);
        if step.starts_with("thaw") {
            manager.compact_sessions(&apply(), || false).unwrap();
        }
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "session_manager::store_tests::killed_child",
                "--nocapture",
            ])
            .env(KILL_ENV, step)
            .env(STORE_ENV, &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{step}: {status}");
        assert_eq!(hashes(&dir), original, "after {step}");
        assert_eq!(listed(&manager), without_index(&manager), "after {step}");
        assert_eq!(listed(&manager).len(), original.len(), "after {step}");
        let finished = manager.compact_sessions(&apply(), || false).unwrap();
        assert!(finished.failed.is_empty(), "{step}: {:?}", finished.failed);
        assert_eq!(hashes(&dir), original, "compacted after {step}");
        manager.restore_compacted_sessions(true, || false).unwrap();
        assert_eq!(flat_hashes(&dir), original, "restored after {step}");
    }
}

#[cfg(unix)]
#[test]
fn index_supports_an_aliased_parent_but_never_follows_a_linked_index() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().join("actual");
    let alias = tmp.path().join("alias");
    let sessions = alias.join("sessions");
    std::fs::create_dir_all(parent.join("sessions")).unwrap();
    symlink(&parent, &alias).unwrap();
    drop(MetadataIndex::open(&sessions).expect("index under an aliased parent"));
    let other = tmp.path().join("other");
    let index = sessions.join(INDEX_DIR);
    fs::rename(&index, &other).unwrap();
    symlink(&other, &index).unwrap();
    assert!(MetadataIndex::open(&sessions).is_none());
    assert!(!super::metadata_index::discard(&sessions));
    assert!(other.join("metadata-v1.sqlite3").is_file());
}

#[test]
fn latest_id_keeps_workspace_visibility_and_ties_with_heavy_cost_headers() {
    let (root, manager) = store(INDEX_MIN_DOCUMENTS);
    let workspace = root.path().join("workspace");
    let other = root.path().join("other");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&other).unwrap();
    let dir = manager.sessions_dir();
    let latest = || {
        manager
            .latest_saved_session_id_for_workspace(&workspace)
            .unwrap()
    };
    assert_eq!(latest(), None);
    let now = Utc::now();
    let mut records: Vec<_> = (0..5)
        .map(|index| {
            let mut saved = document(index, index == 1, 1);
            saved["metadata"]["updated_at"] =
                serde_json::json!(now - chrono::Duration::minutes(index as i64));
            saved["metadata"]["workspace"] =
                serde_json::json!(if index == 0 { &other } else { &workspace });
            saved
        })
        .collect();
    records[2]["metadata"]["title"] = DEFAULT_SESSION_TITLE.into();
    records[2]["metadata"]["message_count"] = 0.into();
    let fingerprints: Vec<_> = (0..2048).map(|i| format!("usage-{i}")).collect();
    records[3]["metadata"]["cost"] = serde_json::json!({"usage_source_fingerprints":fingerprints});
    for record in &records {
        put(dir, record);
    }
    assert_eq!(latest().as_deref(), Some("session-0003"));
    let index = MetadataIndex::open(dir).unwrap().rows().unwrap();
    assert!(index["session-0003.json"].header_only);
    let before = flat_hashes(dir);
    assert_eq!(latest().as_deref(), Some("session-0003"));
    let full = manager
        .get_latest_session_for_workspace(&workspace)
        .unwrap()
        .unwrap();
    assert_eq!(full.cost.usage_source_fingerprints.len(), 2048);
    assert_eq!(before, flat_hashes(dir));
    records[4]["metadata"]["updated_at"] = records[3]["metadata"]["updated_at"].clone();
    put(dir, &records[4]);
    let expected = manager
        .get_latest_session_for_workspace(&workspace)
        .unwrap()
        .unwrap();
    assert_eq!(latest(), Some(expected.id));
    records[2]["metadata"]["title_is_custom"] = true.into();
    put(dir, &records[2]);
    assert_eq!(latest().as_deref(), Some("session-0002"));
}

#[test]
fn latest_id_refreshes_changed_rows_and_rejects_an_incomplete_catalog() {
    let (_root, manager) = store(INDEX_MIN_DOCUMENTS);
    let dir = manager.sessions_dir();
    let workspace = Path::new("/repo");
    let latest = || manager.latest_saved_session_id_for_workspace(workspace);
    assert_eq!(latest().unwrap().as_deref(), Some("session-0001"));
    put(dir, &document(1, true, 0));
    assert_eq!(latest().unwrap().as_deref(), Some("session-0003"));
    fs::write(index_db(&manager), b"not a database".repeat(400)).unwrap();
    assert_eq!(latest().unwrap().as_deref(), Some("session-0003"));
    fs::write(dir.join("session-0005.json"), b"{broken").unwrap();
    let error = latest().unwrap_err();
    assert_eq!(
        error.kind(),
        manager
            .get_latest_session_for_workspace(workspace)
            .unwrap_err()
            .kind()
    );
    assert!(error.to_string().contains("session-0005.json"));
}
