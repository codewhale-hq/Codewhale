use super::*;
use crate::context::{HostEnvironment, PluginDiscoveryContext};
use crate::discovery::{DiscoveryConfig, discover_with_context};
use crate::managed_policy::{MANAGED_POLICY_PATH_ENV, ManagedPolicyOutcome, load_managed_policy};
use crate::registry::ensure_private_plugin_state_directory;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

struct Fixture {
    _directory: tempfile::TempDir,
    path: PathBuf,
    key: Ed25519KeyPair,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("enrolled");
        ensure_private_plugin_state_directory(&root).unwrap();
        let path = root.join(SIGNED_POLICY_FILE_NAME);
        let secret = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(secret.as_ref()).unwrap();
        let pin = json!({
            "schema_version":1, "organization_id":"org", "account_id":"member", "key_id":"fixture",
            "public_key":STANDARD.encode(key.public_key().as_ref())
        });
        fs::write(root.join(PIN_FILE), pin.to_string()).unwrap();
        fs::write(
            root.join(FLOOR_FILE),
            r#"{"revision":0,"payload_sha256":""}"#,
        )
        .unwrap();
        Self {
            _directory: directory,
            path,
            key,
        }
    }

    fn payload(&self, revision: u64, allowed: &[PluginId]) -> Value {
        let now = current_time().unwrap();
        json!({
            "schema_version":1, "organization_id":"org", "account_id":"member", "key_id":"fixture",
            "revision":revision,"issued_at":now-30,"expires_at":now+3600,
            "policy":{"schema_version":1, "allow_unlisted":false, "allowed_plugins":allowed}
        })
    }

    fn sign(&self, value: &Value) -> Vec<u8> {
        let bytes = serde_json::to_vec(value).unwrap();
        let signature = self.key.sign(&[DOMAIN, bytes.as_slice()].concat());
        serde_json::to_vec(&Envelope {
            schema_version: 1,
            alg: "ed25519".into(),
            key_id: "fixture".into(),
            payload_b64: STANDARD.encode(bytes),
            sig_b64: STANDARD.encode(signature.as_ref()),
        })
        .unwrap()
    }

    fn denied(&self) {
        assert!(matches!(
            load_managed_policy(&self.path),
            ManagedPolicyOutcome::Invalid(_)
        ));
    }
}

#[test]
fn accepts_platform_bytes_only_with_the_dedicated_pin_and_time_window() {
    let fixture = Fixture::new();
    let vector: Value = serde_json::from_str(include_str!("platform-fixture.json")).unwrap();
    let now = vector["now"].as_u64().unwrap();
    let bytes = serde_json::to_vec(&vector["signed"]).unwrap();
    assert!(verify(&fixture.path, &bytes, now).is_err());
    fs::write(
        fixture.path.with_file_name(PIN_FILE),
        vector["pin"].to_string(),
    )
    .unwrap();
    let (_, floor, policy) = verify(&fixture.path, &bytes, now).unwrap();
    assert_eq!(floor.revision, 1);
    assert!(policy.allows(&PluginId("user/123456789abc/clock".into())));
    assert!(!policy.allows(&PluginId("user/123456789abc/other".into())));
    assert!(verify(&fixture.path, &bytes, now - 1).is_err());
    assert!(verify(&fixture.path, &bytes, now + 3600).is_err());
}

#[test]
fn enrollment_blocks_missing_unsigned_tampered_and_wrongly_bound_delivery() {
    let f = Fixture::new();
    f.denied();
    assert_eq!(
        signed_policy_enrollment(&f.path).unwrap(),
        ("org".into(), "member".into())
    );
    let valid = f.payload(1, &[]);
    fs::write(&f.path, valid["policy"].to_string()).unwrap();
    f.denied();
    for (field, value) in [
        ("account_id", json!("someone-else")),
        ("organization_id", json!("another")),
        ("revision", json!(0)),
        ("issued_at", json!(0)),
        ("expires_at", json!(1)),
        (
            "expires_at",
            json!(current_time().unwrap() + MAX_LIFETIME + 1),
        ),
        ("key_id", json!("other")),
        ("schema_version", json!(2)),
        ("extra", json!(true)),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = value;
        assert!(install_signed_policy(&f.path, &f.sign(&invalid)).is_err());
    }
    for (field, value) in [
        ("allow_unlisted", json!(true)),
        ("extra", json!(1)),
        ("allowed_plugins", json!(["demo"])),
        (
            "allowed_plugins",
            json!(["user/123456789abc/demo", "user/123456789abc/demo"]),
        ),
    ] {
        let mut invalid = valid.clone();
        invalid["policy"][field] = value;
        assert!(install_signed_policy(&f.path, &f.sign(&invalid)).is_err());
    }
    let mut tampered: Value = serde_json::from_slice(&f.sign(&valid)).unwrap();
    tampered["sig_b64"] = json!(STANDARD.encode([0_u8; 64]));
    assert!(install_signed_policy(&f.path, tampered.to_string().as_bytes()).is_err());
    assert!(install_signed_policy(&f.path, &vec![0; MAX_ENVELOPE + 1]).is_err());
    f.denied();
}

#[test]
fn refresh_preserves_the_revision_floor_across_denial_and_restart() {
    let f = Fixture::new();
    let r1 = f.sign(&f.payload(1, &[PluginId("user/123456789abc/clock".into())]));
    let r2 = f.sign(&f.payload(2, &[]));
    assert_eq!(install_signed_policy(&f.path, &r1).unwrap(), 1);
    assert_eq!(install_signed_policy(&f.path, &r1).unwrap(), 1);
    assert!(install_signed_policy(&f.path, &f.sign(&f.payload(1, &[]))).is_err());
    assert_eq!(install_signed_policy(&f.path, &r2).unwrap(), 2);
    assert!(load(&f.path).unwrap().allowed_plugins.is_empty());
    assert!(install_signed_policy(&f.path, &r1).is_err());
    fs::write(&f.path, &r1).unwrap();
    f.denied();
    install_signed_policy(&f.path, &r2).unwrap();
    invalidate_signed_policy(&f.path).unwrap();
    f.denied();
    assert!(install_signed_policy(&f.path, &r1).is_err());
    install_signed_policy(&f.path, &r2).unwrap();
    fs::remove_file(f.path.with_file_name(FLOOR_FILE)).unwrap();
    f.denied();
    assert!(install_signed_policy(&f.path, &r2).is_err());
}

#[test]
fn a_member_cannot_enable_a_previously_trusted_plugin_after_one_refresh() {
    let f = Fixture::new();
    let root = f.path.parent().unwrap();
    let config = DiscoveryConfig {
        workspace: root.join("project"),
        user_plugins_dir: root.join("user"),
        workspace_plugins_dir: root.join("workspace"),
        builtin_plugin_dirs: Vec::new(),
        state_path: root.join("state/plugin-state.json"),
    };
    let plugin = config.user_plugins_dir.join("demo");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(
        plugin.join("plugin.toml"),
        "schema_version = 1\n[plugin]\nname = \"demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let environment = HostEnvironment::from_entries([(
        MANAGED_POLICY_PATH_ENV.into(),
        f.path.clone().into_os_string(),
    )]);
    let context = PluginDiscoveryContext::from_config_and_environment(&config, environment);
    let discover = || discover_with_context(&config, context.clone());
    let id = discover().get("demo").unwrap().id.clone();
    install_signed_policy(&f.path, &f.sign(&f.payload(1, &[id]))).unwrap();
    let mut registry = discover();
    assert!(!registry.is_active("demo"));
    registry.trust("demo").unwrap();
    registry.enable("demo").unwrap();
    assert!(discover().is_active("demo"));
    install_signed_policy(&f.path, &f.sign(&f.payload(2, &[]))).unwrap();
    assert!(registry.enable("demo").is_err());
    assert!(!discover().is_active("demo"));
}
