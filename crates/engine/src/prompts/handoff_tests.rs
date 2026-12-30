use super::load_handoff_block;
use tempfile::tempdir;

#[test]
fn a_regular_relay_file_loads_from_either_path() {
    for relative in [".codewhale/handoff.md", ".deepseek/handoff.md"] {
        let workspace = tempdir().unwrap();
        let path = workspace.path().join(relative);
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "relay body").unwrap();
        let block = load_handoff_block(workspace.path()).expect("relay block");
        assert!(block.contains("relay body"), "{block}");
        assert!(block.contains(".codewhale/handoff.md"), "{block}");
        assert!(
            workspace
                .path()
                .join(".codewhale")
                .join("handoff.md")
                .is_file()
        );
    }
}

#[test]
fn pinned_base_prompt_leaves_tool_guidance_to_the_runtime() {
    use super::text::{BASE_PROMPT, GOAL_CONTINUATION_PROMPT};
    for tool in [
        "`edit`",
        "`write`",
        "`read`",
        "`bash`",
        "`tool_search`",
        "`load_skill`",
        "`agent`",
        "`create_goal`",
        "`update_goal`",
    ] {
        assert!(!BASE_PROMPT.contains(tool), "base prompt names {tool}");
    }
    assert!(!BASE_PROMPT.contains("load_skill"));
    assert!(!GOAL_CONTINUATION_PROMPT.contains("`agent`"));
}

#[cfg(unix)]
#[test]
fn relay_files_are_not_read_through_links() {
    use super::{system_prompt_flat_text, system_prompt_for_mode_with_context};
    use std::os::unix::fs::symlink;
    for directory in [".codewhale", ".deepseek"] {
        for linked_directory in [false, true] {
            let workspace = tempdir().unwrap();
            let outside = tempdir().unwrap();
            let target = outside.path().join("handoff.md");
            std::fs::write(&target, "separate text").unwrap();
            let parent = workspace.path().join(directory);
            if linked_directory {
                symlink(outside.path(), &parent).unwrap();
            } else {
                std::fs::create_dir(&parent).unwrap();
                symlink(&target, parent.join("handoff.md")).unwrap();
            }

            assert_eq!(load_handoff_block(workspace.path()), None);
            let prompt = system_prompt_flat_text(&system_prompt_for_mode_with_context(
                workspace.path(),
                None,
            ));
            assert!(!prompt.contains("separate text"));
        }
    }
}

#[cfg(unix)]
#[test]
fn a_linked_primary_relay_does_not_select_the_legacy_file() {
    use std::os::unix::fs::symlink;
    let workspace = tempdir().unwrap();
    let primary = workspace.path().join(".codewhale");
    let legacy = workspace.path().join(".deepseek");
    std::fs::create_dir(&primary).unwrap();
    std::fs::create_dir(&legacy).unwrap();
    std::fs::write(legacy.join("handoff.md"), "legacy body").unwrap();
    symlink("missing.md", primary.join("handoff.md")).unwrap();
    assert_eq!(load_handoff_block(workspace.path()), None);
}

#[cfg(unix)]
#[test]
fn a_home_workspace_reads_its_relocated_state_directory() {
    use crate::test_support::{EnvVarGuard, lock_test_env};
    use std::os::unix::fs::symlink;
    let _lock = lock_test_env();
    let home = tempdir().unwrap();
    let state = tempdir().unwrap();
    let _home = EnvVarGuard::set("HOME", home.path().as_os_str());
    std::fs::write(state.path().join("handoff.md"), "relay body").unwrap();
    symlink(state.path(), home.path().join(".codewhale")).unwrap();
    let block = load_handoff_block(home.path()).expect("relay block");
    assert!(block.contains("relay body"), "{block}");
}
