use super::*;
use crate::session_manager::{SessionManager, SessionMutator, create_saved_session};
use crate::tools::file::ListDirTool;
use crate::tools::file_tool::{ReadTool, WriteTool};
use crate::tools::spec::ToolSpec;
use codewhale_runtime::artifacts::{TEST_ARTIFACT_SESSIONS_GUARD, set_test_artifact_sessions_root};

struct Reset(Option<PathBuf>);

impl Drop for Reset {
    fn drop(&mut self) {
        set_test_artifact_sessions_root(self.0.take());
    }
}

fn with_sessions<F: Future<Output = ()>>(run: impl FnOnce(PathBuf, PathBuf) -> F) {
    let _guard = TEST_ARTIFACT_SESSIONS_GUARD
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let folder = tempdir().unwrap();
    let sessions = folder.path().join("sessions");
    let workspace = folder.path().join("workspace");
    fs::create_dir(&workspace).unwrap();
    let _reset = Reset(set_test_artifact_sessions_root(Some(sessions.clone())));
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(run(sessions, workspace));
}

fn engine_at(workspace: &Path, id: &str) -> Engine {
    Engine::new(
        EngineConfig {
            workspace: workspace.to_owned(),
            session_id: Some(id.to_owned()),
            ..Default::default()
        },
        &Config::default(),
    )
    .0
}

#[test]
fn scratch_survives_history_replacement_and_resume_until_session_deletion() {
    with_sessions(|sessions, workspace| async move {
        let manager = SessionManager::new(sessions.clone()).unwrap();
        let saved = create_saved_session(&[], "test-model", &workspace, 0, None);
        let id = &saved.metadata.id;
        manager.save_session(&saved).unwrap();
        let mut engine = engine_at(&workspace, id);
        let message = engine.user_text_message_with_turn_metadata("take notes".into());
        assert!(
            matches!(message.content.last(), Some(ContentBlock::Text { text, .. }) if text.contains("scratch://notes.md"))
        );
        let ctx = engine.build_tool_context(AppMode::Agent, false);
        let path = "scratch://investigation.md";
        let request = json!({"path":path,"content":"first\nsecond"});
        let dry = json!({"path":path,"content":"first","dry_run":true});
        WriteTool.execute(dry, &ctx).await.unwrap();
        assert!(!sessions.join(id).join("scratch-v1.json").exists());
        WriteTool.execute(request, &ctx).await.unwrap();
        assert!(!workspace.join("scratch:").exists());
        let stale = json!({"path":path,"content":"changed","expected_hash":"sha256:wrong"});
        assert!(WriteTool.execute(stale, &ctx).await.is_err());
        let child = engine.child_tool_context(ctx);
        assert!(
            ReadTool
                .execute(json!({"path":path}), &child)
                .await
                .is_err()
        );
        engine.session.replace_messages(vec![message]);
        engine.restore_session_history(vec![], None, false);
        let ctx = engine.build_tool_context(AppMode::Agent, false);
        let page = ReadTool
            .execute(json!({"path":path,"offset":2}), &ctx)
            .await
            .unwrap();
        assert!(page.content.contains("2: second"));
        let _ = engine.install_synced_session_id("different-id".into());
        assert!(
            ReadTool
                .execute(
                    json!({"path":path}),
                    &engine.build_tool_context(AppMode::Agent, false)
                )
                .await
                .is_err()
        );
        drop(engine);
        for archived in [true, false] {
            manager
                .set_session_archived(id, archived, SessionMutator::Owner)
                .unwrap();
            assert!(sessions.join(id).join("scratch-v1.json").is_file());
        }
        let resumed = engine_at(&workspace, id);
        let ctx = resumed.build_tool_context(AppMode::Agent, false);
        let list = ListDirTool
            .execute(json!({"path":"scratch://"}), &ctx)
            .await
            .unwrap();
        assert!(list.content.contains("investigation.md"));
        assert!(
            ReadTool
                .execute(json!({"path":path}), &ctx)
                .await
                .unwrap()
                .content
                .contains("first")
        );
        drop(resumed);
        manager.delete_session(id).unwrap();
        assert!(!sessions.join(id).join("scratch-v1.json").exists());
        assert!(!sessions.join(id).join("scratch-v1.lock").exists());
    });
}

#[test]
fn scratch_rejects_path_tricks_credential_shapes_and_links() {
    with_sessions(|sessions, workspace| async move {
        let engine = engine_at(&workspace, "session-a");
        let mut ctx = engine.build_tool_context(AppMode::Agent, false);
        ctx.follow_symlinks = true;
        for path in [
            "scratch://../outside.md",
            "scratch:///etc/passwd",
            "scratch://a\\b.md",
            "scratch://a%2fb.md",
            "scratch://.env",
            "scratch://credentials.txt",
            "scratch://AGENTS.md",
            "scratch://SKILL.md",
            "scratch:/bad.md",
        ] {
            assert!(
                WriteTool
                    .execute(json!({"path":path,"content":"test"}), &ctx)
                    .await
                    .is_err(),
                "{path}"
            );
            assert!(ReadTool.execute(json!({"path":path}), &ctx).await.is_err());
        }
        let path = "scratch://notes.txt";
        for content in ["x".repeat(65537), format!("password = {}", "a".repeat(40))] {
            assert!(
                WriteTool
                    .execute(json!({"path":path,"content":content}), &ctx)
                    .await
                    .is_err()
            );
        }
        assert!(!workspace.join("scratch:").exists());
        assert!(!sessions.join("session-a/scratch-v1.json").exists());
        #[cfg(unix)]
        {
            let target = workspace.join("outside");
            fs::write(&target, r#"{"notes.txt":"hidden"}"#).unwrap();
            fs::create_dir_all(sessions.join("session-a")).unwrap();
            std::os::unix::fs::symlink(&target, sessions.join("session-a/scratch-v1.json"))
                .unwrap();
            assert!(ReadTool.execute(json!({"path":path}), &ctx).await.is_err());
            assert!(
                WriteTool
                    .execute(json!({"path":path,"content":"edited"}), &ctx)
                    .await
                    .is_err()
            );
            assert_eq!(
                fs::read_to_string(target).unwrap(),
                r#"{"notes.txt":"hidden"}"#
            );
        }
    });
}

#[test]
fn scratch_is_session_scoped_across_temporary_and_attached_workspaces() {
    with_sessions(|sessions, workspace| async move {
        let attached = workspace.join("project");
        let temporary = workspace.join("temporary");
        fs::create_dir_all(attached.join(".git")).unwrap();
        fs::create_dir(&temporary).unwrap();
        for (cwd, id) in [(&temporary, "temporary"), (&attached, "project")] {
            let engine = engine_at(cwd, id);
            let ctx = engine.build_tool_context(AppMode::Agent, false);
            let workspace_entries = || {
                fs::read_dir(cwd)
                    .unwrap()
                    .map(|e| e.unwrap().file_name())
                    .collect::<std::collections::BTreeSet<_>>()
            };
            let before = workspace_entries();
            let listing = ListDirTool
                .execute(json!({"path":"scratch://"}), &ctx)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&listing.content).unwrap(),
                json!([])
            );
            WriteTool
                .execute(json!({"path":"scratch://test.txt","content":id}), &ctx)
                .await
                .unwrap();
            assert!(sessions.join(id).join("scratch-v1.json").exists());
            assert_eq!(workspace_entries(), before);
        }
    });
}
