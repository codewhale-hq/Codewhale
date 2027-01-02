use codewhale_memory::policy;
use codewhale_runtime::native_memory::NativeMemoryStore;
use std::process::Command;

#[test]
fn nested_workspace_keeps_git_identity_with_and_without_an_origin() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let nested = root.join("subdir");
    std::fs::create_dir(&nested).unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-b", "main"]);
    let top = git(&["rev-parse", "--show-toplevel"]);
    assert_eq!(
        NativeMemoryStore::workspace_id(&nested).unwrap(),
        Some(policy::sha256(top.as_bytes()))
    );
    let origin = "https://example.invalid/o/repo.git";
    git(&["remote", "add", "origin", origin]);
    assert_eq!(
        NativeMemoryStore::workspace_id(&nested).unwrap(),
        Some(policy::sha256(origin.as_bytes()))
    );
}
