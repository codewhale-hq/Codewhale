use super::super::{SubAgentManager, tests::make_worker_spec};
use super::*;
use codewhale_config::ephemeral_sessions::{
    begin_ephemeral_sessions, discard_ephemeral_sessions, discard_ephemeral_sessions_on_exit,
    ephemeral_sessions_root, redirected,
};
use serde_json::json;

fn manager(root: &Path, id: &str) -> SubAgentManager {
    let mut manager =
        SubAgentManager::new(root.into(), 4).with_state_path(default_state_path(root).unwrap());
    manager.register_worker(make_worker_spec(id, root.into()));
    manager
}

#[test]
fn a_small_publication_keeps_only_the_committed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = manager(dir.path(), "local");
    owner.persist_state_synchronously().unwrap();
    let authority = owner.store_authority.clone().unwrap();
    let raw = fs::read(&authority.path).unwrap();
    assert_eq!(
        authority.published_bytes.lock().as_deref(),
        Some(raw.as_slice())
    );
    {
        let _lease = authority.begin().unwrap();
        let image = authority.current_image().unwrap();
        let decoded = read_durable_subagent_store(dir.path(), &authority.path).unwrap();
        assert_eq!(
            serde_json::to_value(image).unwrap(),
            serde_json::to_value(decoded).unwrap()
        );
    }
    owner
        .worker_records
        .get_mut("local")
        .unwrap()
        .result_summary = Some("x".repeat(MAX_RETAINED_PUBLICATION_BYTES));
    owner.persist_state_synchronously().unwrap();
    assert!(authority.published_bytes.lock().is_none());
    let _lease = authority.begin().unwrap();
    let image = authority.current_image().unwrap();
    assert_eq!(
        image.state.workers[0]
            .result_summary
            .as_ref()
            .unwrap()
            .len(),
        MAX_RETAINED_PUBLICATION_BYTES
    );
}

#[test]
fn failed_publications_never_reuse_cached_bytes_for_a_missing_or_invalid_store() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = manager(dir.path(), "local");
    owner.persist_state_synchronously().unwrap();
    let authority = owner.store_authority.clone().unwrap();
    let raw = fs::read(&authority.path).unwrap();
    let revision = authority.current_image().unwrap().revision;
    assert_eq!(
        authority.published_bytes.lock().as_deref(),
        Some(raw.as_slice())
    );

    fs::remove_file(&authority.path).unwrap();
    assert!(owner.persist_state_synchronously().is_err());
    assert!(!authority.path.try_exists().unwrap());
    fs::write(&authority.path, b"{").unwrap();
    assert!(owner.persist_state_synchronously().is_err());
    assert_eq!(fs::read(&authority.path).unwrap(), b"{");
    assert_eq!(
        authority.published_bytes.lock().as_deref(),
        Some(raw.as_slice())
    );

    fs::write(&authority.path, raw).unwrap();
    owner.persist_state_synchronously().unwrap();
    assert_eq!(authority.current_image().unwrap().revision, revision + 1);
}

#[test]
fn transactions_see_same_size_edits_and_saves_preserve_other_writers() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = manager(dir.path(), "first");
    first.persist_state_synchronously().unwrap();
    let authority = first.store_authority.clone().unwrap();
    let raw = fs::read_to_string(&authority.path).unwrap();
    let changed = raw.replace("inspect the repo", "inspect the code");
    assert_ne!(changed, raw);
    assert_eq!(changed.len(), raw.len());
    fs::write(&authority.path, changed).unwrap();
    {
        let _lease = authority.begin().unwrap();
        let image = authority.current_image().unwrap();
        assert_eq!(image.state.workers[0].spec.objective, "inspect the code");
    }
    let mut second = manager(dir.path(), "second");
    second.persist_state_synchronously().unwrap();
    first.persist_state_synchronously().unwrap();
    let image = read_durable_subagent_store(dir.path(), &authority.path).unwrap();
    assert_eq!(image.revision, 3);
    assert_eq!(image.record_writers["first"], authority.writer);
    assert_eq!(
        image.record_writers["second"],
        second.store_authority.as_ref().unwrap().writer
    );
}

#[test]
fn an_unrecognized_document_keeps_the_original_decoder_contract() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = manager(dir.path(), "local");
    owner.persist_state_synchronously().unwrap();
    let authority = owner.store_authority.unwrap();
    let raw = fs::read_to_string(&authority.path).unwrap();
    let image = decode_subagent_store(&raw, false).unwrap();
    let duplicate = raw.replacen('{', r#"{"revision":0,"future":true,"#, 1);
    fs::write(&authority.path, duplicate).unwrap();
    {
        let _lease = authority.begin().unwrap();
        assert_eq!(authority.current_image().unwrap().revision, image.revision);
    }
    let legacy = serde_json::to_string(&image.state).unwrap();
    assert!(decode_subagent_store(&legacy, true).is_ok());
    for invalid in [
        legacy,
        json!([3, image.revision, image.state, {}, {}]).to_string(),
        raw.replacen('{', r#"{"future":1e999,"#, 1),
        raw.replacen('{', r#"{"future":"\uD800","#, 1),
        raw[..raw.len() - 1].to_owned(),
    ] {
        assert!(decode_subagent_store(&invalid, false).is_err());
        fs::write(&authority.path, invalid).unwrap();
        assert!(authority.begin().is_err());
    }
}

#[test]
fn prepared_workers_keep_the_previous_attempt_default_and_validation() {
    let dir = tempfile::tempdir().unwrap();
    let mut owner = manager(dir.path(), "prepared");
    let worker = owner.worker_records.get_mut("prepared").unwrap();
    worker.prepared_generation = Some(2);
    worker.spec.launch_manifest = Some(
        serde_json::from_value(json!({
            "owner_session": "root",
            "child_id": "prepared",
            "profile": worker.spec.runtime_profile,
            "prompt": worker.spec.objective,
            "worktree": false,
            "writable_roots": [],
            "generation": 2
        }))
        .unwrap(),
    );
    owner.persist_state_synchronously().unwrap();
    let authority = owner.store_authority.unwrap();
    {
        let _lease = authority.begin().unwrap();
        let image = authority.current_image().unwrap();
        assert!(!image.state.workers[0].prepared_previous_attempt_unsettled);
    }
    let mut older: Value = serde_json::from_slice(&fs::read(&authority.path).unwrap()).unwrap();
    older["state"]["workers"][0]
        .as_object_mut()
        .unwrap()
        .remove("prepared_previous_attempt_unsettled");
    fs::write(&authority.path, serde_json::to_vec(&older).unwrap()).unwrap();
    {
        let _lease = authority.begin().unwrap();
        assert!(
            authority.current_image().unwrap().state.workers[0].prepared_previous_attempt_unsettled
        );
    }
    older["state"]["workers"][0]["prepared_generation"] = json!(3);
    fs::write(&authority.path, serde_json::to_vec(&older).unwrap()).unwrap();
    assert!(authority.begin().is_err());
}

#[test]
fn ephemeral_publish_cannot_recreate_a_store_after_teardown() -> Result<()> {
    const CHILD: &str = "CODEWHALE_TEST_EPHEMERAL_PUBLISHER";
    if std::env::var_os(CHILD).is_none() {
        let temp = tempfile::tempdir()?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "tools::subagent::store::tests::ephemeral_publish_cannot_recreate_a_store_after_teardown"])
            .env(CHILD, "1")
            .env("TMPDIR", temp.path())
            .env("TEMP", temp.path())
            .env("TMP", temp.path())
            .output()?;
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }

    begin_ephemeral_sessions()?;
    let root = ephemeral_sessions_root().expect("temporary root");
    let path = default_state_path(&root)?;
    let authority = SubAgentStoreAuthority::open(&root, &path, "boot_temporary")?;
    let lease = authority.begin()?;
    let payload = PersistedSubAgentState {
        snapshot_sequence: 1,
        ..Default::default()
    };
    let publisher = authority.clone();
    let writer = std::thread::spawn(move || publisher.publish(&payload, None, None));
    let started = Instant::now();
    discard_ephemeral_sessions_on_exit();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(redirected("sessions").is_err());
    assert!(root.join(".owner.lock").is_file());
    assert!(
        authority
            .publish(&PersistedSubAgentState::default(), None, None)
            .is_err()
    );
    drop(lease);
    if let Err(error) = writer.join().expect("publisher thread") {
        assert!(
            error.to_string().contains("temporary store is closed"),
            "{error}"
        );
    }
    discard_ephemeral_sessions();
    assert!(!root.exists());
    assert!(authority.begin().is_err());
    assert!(
        authority
            .publish(&PersistedSubAgentState::default(), None, None)
            .is_err()
    );
    assert!(SubAgentStoreAuthority::open(&root, &path, "boot_late").is_err());
    assert!(
        create_private_subagent_transcript(&root, &root.join("transcripts/late"), b"late").is_err()
    );
    assert!(!root.exists());
    Ok(())
}
