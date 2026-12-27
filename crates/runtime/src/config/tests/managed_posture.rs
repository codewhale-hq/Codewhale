use std::fs;

use codewhale_execpolicy::ApprovalMode;

use super::{HeldPosture, PostureLimit, RunPosture};
use crate::config::Config;
use crate::test_support::{EnvVarGuard, lock_test_env};

struct Policy {
    _dir: tempfile::TempDir,
    _managed: EnvVarGuard,
    config: Config,
}

fn policy(requirements: Option<&str>, managed: &str) -> Policy {
    let dir = tempfile::tempdir().expect("tempdir");
    let managed_path = dir.path().join("managed.toml");
    fs::write(&managed_path, managed).expect("managed config");
    let requirements_path = dir.path().join("requirements.toml");
    if let Some(requirements) = requirements {
        fs::write(&requirements_path, requirements).expect("requirements");
    }
    let mut config: Config = toml::from_str(managed).expect("config");
    config.requirements_path = Some(requirements_path.display().to_string());
    Policy {
        _managed: EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", &managed_path),
        _dir: dir,
        config,
    }
}

fn run(approval: ApprovalMode) -> RunPosture<'static> {
    RunPosture {
        approval: Some(approval),
        sandbox_mode: None,
        unsandboxed_retry: false,
        external_agent: false,
    }
}

fn approval_limit(limit: Option<PostureLimit>) -> bool {
    matches!(limit, Some(PostureLimit::Approval { .. }))
}

fn sandbox_limit(limit: Option<PostureLimit>) -> bool {
    matches!(limit, Some(PostureLimit::Sandbox { .. }))
}

#[test]
fn no_policy_limits_nothing() {
    let _env = lock_test_env();
    let policy = policy(None, "");
    for approval in ApprovalMode::PERMISSION_CYCLE {
        for sandbox_mode in [None, Some("read-only"), Some("danger-full-access")] {
            for flag in [false, true] {
                let run = RunPosture {
                    sandbox_mode,
                    unsandboxed_retry: flag,
                    external_agent: flag,
                    ..run(approval)
                };
                assert_eq!(policy.config.posture_limit(run).unwrap(), None);
            }
        }
    }
    assert!(!policy.config.shell_is_managed_off());
    assert!(policy.config.allow_shell_for_run(true));
}

#[test]
fn allowed_approval_policies_cap_looser_runs_only() {
    let _env = lock_test_env();
    let policy = policy(Some("allowed_approval_policies = ['ask']\n"), "");
    let limit = |approval| policy.config.posture_limit(run(approval)).unwrap();
    assert_eq!(
        limit(ApprovalMode::Bypass),
        Some(PostureLimit::Approval {
            allowed: "ask".into()
        })
    );
    assert!(approval_limit(limit(ApprovalMode::AcceptEdits)));
    assert!(approval_limit(limit(ApprovalMode::Auto)));
    assert_eq!(limit(ApprovalMode::Suggest), None);
    assert_eq!(limit(ApprovalMode::Never), None);

    let plan = RunPosture {
        approval: None,
        ..run(ApprovalMode::Suggest)
    };
    assert_eq!(policy.config.posture_limit(plan).unwrap(), None);
    let retry = RunPosture {
        unsandboxed_retry: true,
        ..plan
    };
    assert!(approval_limit(policy.config.posture_limit(retry).unwrap()));
}

#[test]
fn a_policy_that_allows_full_access_permits_it() {
    let _env = lock_test_env();
    for (requirements, managed) in [
        (
            Some("allowed_approval_policies = ['on-request', 'full-access']\n"),
            "",
        ),
        (
            Some("allowed_sandbox_modes = ['workspace-write', 'danger-full-access']\n"),
            "",
        ),
        (None, "approval_policy = 'full-access'\n"),
    ] {
        let policy = policy(requirements, managed);
        let full = RunPosture {
            unsandboxed_retry: true,
            external_agent: true,
            ..run(ApprovalMode::Bypass)
        };
        assert_eq!(policy.config.posture_limit(full).unwrap(), None);
    }
}

#[test]
fn a_managed_approval_policy_caps_the_run() {
    let _env = lock_test_env();
    let policy = policy(None, "approval_policy = 'on-request'\n");
    assert_eq!(
        policy
            .config
            .posture_limit(run(ApprovalMode::Bypass))
            .unwrap(),
        Some(PostureLimit::Approval {
            allowed: "on-request".into()
        })
    );
    assert_eq!(
        policy
            .config
            .posture_limit(run(ApprovalMode::Suggest))
            .unwrap(),
        None
    );
}

#[test]
fn a_personal_approval_policy_is_not_a_managed_one() {
    let _env = lock_test_env();
    let mut policy = policy(None, "");
    policy.config.approval_policy = Some("on-request".into());
    policy.config.sandbox_mode = Some("read-only".into());
    policy.config.allow_shell = Some(false);
    let full = RunPosture {
        sandbox_mode: Some("danger-full-access"),
        unsandboxed_retry: true,
        external_agent: true,
        ..run(ApprovalMode::Bypass)
    };
    assert_eq!(policy.config.posture_limit(full).unwrap(), None);
    assert!(policy.config.allow_shell_for_run(true));
    assert!(!policy.config.allow_shell_for_run(false));
}

#[test]
fn sandbox_limits_follow_the_effective_sandbox() {
    let _env = lock_test_env();
    let mut policy = policy(Some("allowed_sandbox_modes = ['workspace-write']\n"), "");
    assert!(sandbox_limit(
        policy
            .config
            .posture_limit(run(ApprovalMode::Bypass))
            .unwrap()
    ));
    let named = |sandbox_mode| RunPosture {
        sandbox_mode: Some(sandbox_mode),
        ..run(ApprovalMode::Bypass)
    };
    for allowed in ["workspace-write", "read-only"] {
        assert_eq!(policy.config.posture_limit(named(allowed)).unwrap(), None);
    }
    for refused in ["external-sandbox", "danger-full-access"] {
        assert!(sandbox_limit(
            policy.config.posture_limit(named(refused)).unwrap()
        ));
    }

    policy.config.sandbox_mode = Some("workspace-write".into());
    let native = run(ApprovalMode::Bypass);
    assert_eq!(policy.config.posture_limit(native).unwrap(), None);
    let external = RunPosture {
        external_agent: true,
        ..native
    };
    assert!(sandbox_limit(
        policy.config.posture_limit(external).unwrap()
    ));
}

#[test]
fn a_managed_sandbox_mode_caps_the_run() {
    let _env = lock_test_env();
    let policy = policy(None, "sandbox_mode = 'read-only'\n");
    let named = RunPosture {
        sandbox_mode: Some("workspace-write"),
        ..run(ApprovalMode::Suggest)
    };
    assert!(sandbox_limit(policy.config.posture_limit(named).unwrap()));
    assert_eq!(
        policy
            .config
            .posture_limit(run(ApprovalMode::Bypass))
            .unwrap(),
        None
    );
}

#[test]
fn a_managed_shell_switch_outranks_automatic_approval() {
    let _env = lock_test_env();
    let policy = policy(None, "allow_shell = false\n");
    assert!(policy.config.shell_is_managed_off());
    assert!(!policy.config.allow_shell_for_run(true));
    let native = run(ApprovalMode::Bypass);
    assert_eq!(policy.config.posture_limit(native).unwrap(), None);
    let external = RunPosture {
        external_agent: true,
        ..native
    };
    assert_eq!(
        policy.config.posture_limit(external).unwrap(),
        Some(PostureLimit::Shell)
    );
}

#[test]
fn an_unreadable_policy_fails_closed() {
    let _env = lock_test_env();
    let policy = policy(Some("allowed_approval_policies = 'ask'\n"), "");
    assert!(
        policy
            .config
            .posture_limit(run(ApprovalMode::Bypass))
            .is_err()
    );
    assert!(policy.config.approval_policy_is_requirements_managed());

    let _managed = EnvVarGuard::set(
        "CODEWHALE_MANAGED_CONFIG_PATH",
        policy._dir.path().join("missing.toml"),
    );
    assert!(policy.config.shell_is_managed_off());
}

fn held(policy: &Policy, wanted: Option<ApprovalMode>, external_agent: bool) -> HeldPosture {
    policy
        .config
        .policy_limits()
        .unwrap()
        .hold(&policy.config, wanted, external_agent)
}

fn posture(approval: Option<ApprovalMode>, sandbox_mode: Option<&str>) -> HeldPosture {
    HeldPosture {
        approval,
        sandbox_mode: sandbox_mode.map(str::to_owned),
    }
}

#[test]
fn holding_without_a_policy_changes_nothing() {
    let _env = lock_test_env();
    let mut policy = policy(None, "");
    for configured in [
        None,
        Some("read-only"),
        Some("workspace-write"),
        Some("external-sandbox"),
        Some("danger-full-access"),
    ] {
        policy.config.sandbox_mode = configured.map(str::to_owned);
        for external_agent in [false, true] {
            for wanted in [
                ApprovalMode::Never,
                ApprovalMode::Suggest,
                ApprovalMode::AcceptEdits,
                ApprovalMode::Auto,
                ApprovalMode::Bypass,
            ] {
                assert_eq!(
                    held(&policy, Some(wanted), external_agent),
                    posture(Some(wanted), None),
                    "{wanted:?} {configured:?} {external_agent}"
                );
            }
            assert_eq!(held(&policy, None, external_agent), posture(None, None));
        }
    }
    assert!(policy.config.unsandboxed_retry_is_allowed());
    assert!(policy.config.full_access_override_is_allowed());
}

#[test]
fn holding_takes_the_closest_allowed_approval() {
    let _env = lock_test_env();
    for (requirements, managed, wanted, expected) in [
        (
            Some("allowed_approval_policies = ['on-request']\n"),
            "",
            ApprovalMode::Bypass,
            ApprovalMode::Suggest,
        ),
        (
            Some("allowed_approval_policies = ['on-request', 'full-access']\n"),
            "",
            ApprovalMode::Auto,
            ApprovalMode::Suggest,
        ),
        (
            Some("allowed_approval_policies = ['on-request', 'full-access']\n"),
            "",
            ApprovalMode::Bypass,
            ApprovalMode::Bypass,
        ),
        (
            None,
            "approval_policy = 'on-request'\n",
            ApprovalMode::Bypass,
            ApprovalMode::Suggest,
        ),
        (
            None,
            "approval_policy = 'never'\n",
            ApprovalMode::Bypass,
            ApprovalMode::Never,
        ),
        (
            Some("allowed_approval_policies = ['never']\n"),
            "approval_policy = 'never'\n",
            ApprovalMode::Suggest,
            ApprovalMode::Never,
        ),
    ] {
        let policy = policy(requirements, managed);
        for external_agent in [false, true] {
            assert_eq!(
                held(&policy, Some(wanted), external_agent),
                posture(Some(expected), None),
                "{requirements:?} {managed} {wanted:?} {external_agent}"
            );
        }
        assert_eq!(held(&policy, None, false), posture(None, None));
    }
}

#[test]
fn a_sandbox_policy_tightens_the_sandbox_and_keeps_the_approval() {
    let _env = lock_test_env();
    for (requirements, managed) in [
        (Some("allowed_sandbox_modes = ['workspace-write']\n"), ""),
        (None, "sandbox_mode = 'workspace-write'\n"),
    ] {
        let mut policy = policy(requirements, managed);
        policy.config.sandbox_mode = None;
        assert_eq!(
            held(&policy, Some(ApprovalMode::Bypass), false),
            posture(Some(ApprovalMode::Bypass), Some("workspace-write")),
            "{requirements:?} {managed}"
        );
        assert_eq!(
            held(&policy, Some(ApprovalMode::Suggest), false),
            posture(Some(ApprovalMode::Suggest), None)
        );
        assert_eq!(
            held(&policy, Some(ApprovalMode::Bypass), true),
            posture(Some(ApprovalMode::Auto), None)
        );
        assert!(!policy.config.unsandboxed_retry_is_allowed());
    }

    let read_only = policy(None, "sandbox_mode = 'read-only'\n");
    assert_eq!(
        held(&read_only, Some(ApprovalMode::Bypass), false),
        posture(Some(ApprovalMode::Bypass), None)
    );
    assert_eq!(
        held(&read_only, Some(ApprovalMode::Bypass), true),
        posture(None, None)
    );
}

#[test]
fn a_managed_shell_setting_limits_full_access_external_agents_only() {
    let _env = lock_test_env();
    let policy = policy(None, "allow_shell = false\n");
    assert!(policy.config.policy_limits().unwrap().shell_is_off());
    assert_eq!(
        held(&policy, Some(ApprovalMode::Bypass), false),
        posture(Some(ApprovalMode::Bypass), None)
    );
    assert_eq!(
        held(&policy, Some(ApprovalMode::Bypass), true),
        posture(Some(ApprovalMode::Auto), None)
    );
}

#[test]
fn full_access_overrides_follow_every_policy_source() {
    let _env = lock_test_env();
    for (requirements, managed, allowed) in [
        (None, "", true),
        (None, "approval_policy = 'full-access'\n", true),
        (None, "approval_policy = 'on-request'\n", false),
        (
            Some("allowed_approval_policies = ['on-request']\n"),
            "",
            false,
        ),
        (
            Some("allowed_approval_policies = ['full-access']\n"),
            "",
            false,
        ),
        (Some("allowed_approval_policies = 'ask'\n"), "", false),
    ] {
        let policy = policy(requirements, managed);
        assert_eq!(
            policy.config.full_access_override_is_allowed(),
            allowed,
            "{requirements:?} {managed}"
        );
    }
    let unreadable = policy(Some("allowed_approval_policies = 'ask'\n"), "");
    assert!(unreadable.config.policy_limits().is_err());
    assert!(!unreadable.config.unsandboxed_retry_is_allowed());
}

#[test]
fn limits_added_after_launch_supersede_the_loaded_baseline() {
    let _env = lock_test_env();
    let mut p = policy(None, "");
    p.config.approval_policy = Some("full-access".into());
    p.config.sandbox_mode = Some("danger-full-access".into());
    assert!(p.config.unsandboxed_retry_is_allowed());
    fs::write(
        p._dir.path().join("requirements.toml"),
        "allowed_approval_policies = ['on-request']\nallowed_sandbox_modes = ['read-only']\n",
    )
    .unwrap();
    let limits = p.config.policy_limits().unwrap();
    assert!(limits.requires_external_mode());
    assert!(limits.requires_local_controls());
    assert!(!p.config.unsandboxed_retry_is_allowed());
    assert_eq!(
        limits.hold(&p.config, Some(ApprovalMode::Bypass), false),
        posture(Some(ApprovalMode::Suggest), Some("read-only"))
    );
}
