use super::*;
#[test]
fn corrupted_saved_branch_refuses_read_and_write_without_truncating_source() {
    let tmp = tempfile::tempdir().unwrap();
    let manager = SessionManager::new(tmp.path().join("sessions")).unwrap();
    let message = Message {
        role: codewhale_models::Role::User,
        content: vec![ContentBlock::Text {
            text: "retained".into(),
            cache_control: None,
        }],
    };
    let mut session = create_saved_session_with_id_and_mode(
        "corrupt-graph".into(),
        &[message],
        "test-model",
        tmp.path(),
        0,
        None,
        None,
    );
    let mut empty_root = session.clone();
    empty_root.metadata.id = "empty-root-graph".into();
    let mut alternative = session.messages.clone();
    alternative[0].role = codewhale_models::Role::Assistant;
    let graph = empty_root.journal.as_mut().unwrap();
    graph.rebranch_active_messages(&alternative);
    let retained_entries = graph.entries.clone();
    assert_eq!(retained_entries.len(), 2);
    graph.rebranch_active_messages(&[] as &[codewhale_models::Message]);
    empty_root.leaf_id = None;
    empty_root.messages.clear();
    empty_root.metadata.message_count = 0;
    manager.save_session(&empty_root).unwrap();
    let observed = manager
        .load_session_snapshot_bounded(
            "empty-root-graph",
            codewhale_protocol::MAX_CANONICAL_HISTORY_BYTES,
        )
        .unwrap();
    assert!(observed.messages.is_empty());
    assert_eq!(observed.leaf_id, None);
    assert_eq!(observed.journal.as_ref().unwrap().leaf_id, None);
    assert_eq!(observed.journal.as_ref().unwrap().entries, retained_entries);
    let graph = session.journal.as_mut().unwrap();
    graph.entries[0].parent_id = Some(graph.entries[0].id.clone());
    let bytes = serde_json::to_vec(&session).unwrap();
    let path = manager.validated_session_path("corrupt-graph").unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(
        manager
            .load_session_snapshot("corrupt-graph")
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert!(manager.save_session(&session).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(
        SavedSession::import_foreign(
            session.export_container("fixture"),
            tmp.path().into(),
            "test-model".into()
        )
        .is_err()
    );
}
