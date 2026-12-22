use std::path::Path;
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

const SEEDED_CONFIG: &str = r#"{
  "servers": {
    "keep": {
      "command": "original",
      "args": ["--stdio"],
      "env": {
        "API_KEY": "secret"
      },
      "headers": {
        "X-Team": "core"
      },
      "enabled_tools": ["search"],
      "disabled_tools": ["write"],
      "enabled": false,
      "disabled": true
    }
  }
}
"#;

struct Fixture {
    home: TempDir,
    workspace: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let home = TempDir::new().expect("home");
        std::fs::create_dir_all(home.path().join(".codewhale")).expect("config dir");
        let workspace = TempDir::new().expect("workspace");
        std::fs::write(Self::mcp_config_path(&home), SEEDED_CONFIG).expect("seed mcp config");
        Self { home, workspace }
    }

    fn mcp_config_path(home: &TempDir) -> std::path::PathBuf {
        home.path().join(".codewhale").join("mcp.json")
    }

    fn config_path(&self) -> std::path::PathBuf {
        Self::mcp_config_path(&self.home)
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut command = Command::new(crate::binary::codewhale());
        command.env_clear();
        for key in [
            "PATH",
            "TMPDIR",
            "TEMP",
            "TMP",
            "TERM",
            "LANG",
            "LC_ALL",
            "SystemRoot",
            "WINDIR",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .current_dir(self.workspace.path())
            .arg("--workspace")
            .arg(self.workspace.path())
            .arg("--no-project-config")
            .args(args)
            .env("HOME", self.home.path())
            .env("USERPROFILE", self.home.path())
            .env("XDG_CONFIG_HOME", self.home.path().join(".config"))
            .env(
                "CODEWHALE_CONFIG_PATH",
                self.home.path().join(".codewhale").join("config.toml"),
            )
            .env("RUST_LOG", "warn")
            .stdin(Stdio::null())
            .output()
            .expect("run codewhale")
    }
}

fn read_config(path: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(path).expect("read mcp config")).expect("parse config")
}

#[test]
fn mcp_add_refuses_existing_name_and_adds_fresh_name() {
    let fixture = Fixture::new();
    let path = fixture.config_path();
    let before = std::fs::read(&path).expect("read seeded config");

    let output = fixture.run(&["mcp", "add", "keep", "--command", "other"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "duplicate `mcp add` must fail\nstdout:\n{}\nstderr:\n{stderr}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        stderr.contains("already exists"),
        "expected duplicate refusal in stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("Edit its entry"),
        "expected config-edit guidance in stderr:\n{stderr}"
    );
    assert!(
        !stderr.to_ascii_lowercase().contains("remove"),
        "refusal must not tell the user to remove the entry first:\n{stderr}"
    );
    assert_eq!(
        std::fs::read(&path).expect("read config after refusal"),
        before,
        "refused add must leave the file byte-identical"
    );
    let after = read_config(&path);
    let keep = &after["servers"]["keep"];
    assert_eq!(keep["command"], "original");
    assert_eq!(keep["enabled"], false);
    assert_eq!(keep["disabled"], true);
    assert_eq!(keep["env"]["API_KEY"], "secret");
    assert_eq!(keep["headers"]["X-Team"], "core");
    assert_eq!(keep["enabled_tools"][0], "search");
    assert_eq!(keep["disabled_tools"][0], "write");

    let output = fixture.run(&["mcp", "add", "fresh", "--command", "other"]);
    assert!(
        output.status.success(),
        "fresh `mcp add` must succeed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let after = read_config(&path);
    assert_eq!(after["servers"]["fresh"]["command"], "other");
    assert_eq!(after["servers"]["keep"]["command"], "original");
    assert_eq!(after["servers"]["keep"]["enabled"], false);
}
