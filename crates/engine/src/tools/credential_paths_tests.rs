use super::*;
use crate::test_support::{EnvVarGuard, lock_test_env};
use tempfile::tempdir;

fn scoped(root: &Path) -> Vec<EnvVarGuard> {
    vec![
        EnvVarGuard::set("HOME", root),
        EnvVarGuard::set("USERPROFILE", root),
        EnvVarGuard::set("CODEWHALE_HOME", root.join("active")),
        EnvVarGuard::remove("CODEWHALE_CONFIG_PATH"),
        EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH"),
    ]
}

#[test]
fn one_resolved_set_covers_existing_missing_and_linked_credentials() {
    let _lock = lock_test_env();
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let _env = scoped(&root);
    for dir in ["active/secrets", ".codewhale", "project"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    fs::write(root.join("active/config.toml"), "").unwrap();
    fs::write(root.join("active/secrets/vault.json"), "").unwrap();
    fs::write(root.join("project/config.toml"), "").unwrap();

    let paths = CredentialPaths::resolve();
    for refused in [
        "active/config.toml",
        "active/config.toml.bak",
        "active/secrets",
        "active/secrets/vault.json",
        "active/secrets/missing/later.json",
        ".codewhale/config.toml",
        ".codewhale/secrets/vault.json",
        ".deepseek/config.toml",
        "project/../active/config.toml",
    ] {
        assert!(paths.contains(&root.join(refused)), "{refused}");
    }
    for allowed in [
        "project/config.toml",
        "project/missing.txt",
        "active/config.toml.old",
        "active/secrets-example/vault.json",
        "active",
    ] {
        assert!(!paths.contains(&root.join(allowed)), "{allowed}");
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            root.join("active/config.toml"),
            root.join("project/link.toml"),
        )
        .unwrap();
        std::os::unix::fs::symlink(root.join("active/secrets"), root.join("project/vault"))
            .unwrap();
        assert!(paths.contains(&root.join("project/link.toml")));
        assert!(paths.contains(&root.join("project/vault/vault.json")));
    }
}
