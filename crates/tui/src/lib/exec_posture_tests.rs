use codewhale_engine::runtime_options::PermissionMode;
use codewhale_runtime::config::Config;

use super::{ExecPosture, ExecPostureRequest, resolve_exec_posture};
use crate::test_support::{EnvVarGuard, lock_test_env};
use crate::tui::external_agent::resolve_external_agent_posture;

const ASK_ONLY: &str = "allowed_approval_policies = ['on-request']\n";
const WORKSPACE_ONLY: &str = "allowed_sandbox_modes = ['workspace-write']\n";

struct Machine {
    config: Config,
    _env: Vec<EnvVarGuard>,
    _dir: tempfile::TempDir,
}

impl Machine {
    fn new(requirements: Option<&str>, managed: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let managed_path = dir.path().join("managed.toml");
        std::fs::write(&managed_path, managed).expect("managed config");
        let requirements_path = dir.path().join("requirements.toml");
        if let Some(requirements) = requirements {
            std::fs::write(&requirements_path, requirements).expect("requirements");
        }
        let mut config: Config = toml::from_str(managed).expect("config");
        config.requirements_path = Some(requirements_path.display().to_string());
        let env = vec![
            EnvVarGuard::set("LC_ALL", "en_US.UTF-8"),
            EnvVarGuard::set("CODEWHALE_MANAGED_CONFIG_PATH", &managed_path),
            EnvVarGuard::remove("CODEWHALE_YOLO"),
            EnvVarGuard::remove("DEEPSEEK_YOLO"),
            EnvVarGuard::remove("CODEWHALE_FLEET_CAPTURE_ID"),
        ];
        Self {
            config,
            _env: env,
            _dir: dir,
        }
    }

    fn resolve(&mut self, request: ExecPostureRequest) -> anyhow::Result<ExecPosture> {
        resolve_exec_posture(&mut self.config, request)
    }

    fn refusal(&mut self, request: ExecPostureRequest) -> String {
        self.resolve(request)
            .expect_err("the policy must refuse this run")
            .to_string()
    }
}

fn auto() -> ExecPostureRequest {
    ExecPostureRequest {
        auto: true,
        ..ExecPostureRequest::default()
    }
}

fn loosening_requests() -> Vec<(ExecPostureRequest, &'static str)> {
    let none = ExecPostureRequest::default;
    vec![
        (auto(), "--auto"),
        (
            ExecPostureRequest {
                full_access: true,
                ..none()
            },
            "--full-access",
        ),
        (
            ExecPostureRequest {
                permission_mode: Some(PermissionMode::AcceptEdits),
                ..none()
            },
            "--permission-mode accept-edits",
        ),
        (
            ExecPostureRequest {
                permission_mode: Some(PermissionMode::AutoReview),
                ..none()
            },
            "--permission-mode auto-review",
        ),
        (
            ExecPostureRequest {
                permission_mode: Some(PermissionMode::FullAccess),
                ..none()
            },
            "--permission-mode full-access",
        ),
        (
            ExecPostureRequest {
                sandbox: Some("danger-full-access".into()),
                ..none()
            },
            "--sandbox danger-full-access",
        ),
        (
            ExecPostureRequest {
                allow_sandbox_elevation: true,
                ..none()
            },
            "--allow-sandbox-elevation",
        ),
    ]
}

#[test]
fn every_loosening_flag_is_refused_by_name() {
    let _env = lock_test_env();
    for (requirements, managed) in [
        (Some(ASK_ONLY), ""),
        (None, "approval_policy = 'on-request'\n"),
    ] {
        for (request, flag) in loosening_requests() {
            for external_agent in [false, true] {
                let mut machine = Machine::new(requirements, managed);
                let error = machine.refusal(ExecPostureRequest {
                    external_agent,
                    ..request.clone()
                });
                assert!(error.contains(flag), "{flag}: {error}");
                assert!(error.contains("on-request"), "{flag}: {error}");
            }
        }
    }
}

#[test]
fn sandbox_requirements_refuse_flags_that_leave_the_sandbox() {
    let _env = lock_test_env();
    for (request, flag) in loosening_requests() {
        let leaves_sandbox = !matches!(
            request.permission_mode,
            Some(PermissionMode::AcceptEdits | PermissionMode::AutoReview)
        );
        let mut machine = Machine::new(Some(WORKSPACE_ONLY), "");
        let result = machine.resolve(request);
        if leaves_sandbox {
            let error = result.expect_err(flag).to_string();
            assert!(error.contains(flag), "{flag}: {error}");
            assert!(error.contains("workspace-write"), "{flag}: {error}");
        } else {
            assert_eq!(result.expect(flag).notices, Vec::<String>::new());
        }
    }

    let request = ExecPostureRequest {
        sandbox: Some("workspace-write".into()),
        ..auto()
    };
    let mut machine = Machine::new(Some(WORKSPACE_ONLY), "");
    let native = machine.resolve(request.clone()).expect("inside the policy");
    assert!(native.auto_mode);
    assert_eq!(
        machine.config.sandbox_mode.as_deref(),
        Some("workspace-write")
    );
    let error = Machine::new(Some(WORKSPACE_ONLY), "").refusal(ExecPostureRequest {
        external_agent: true,
        ..request
    });
    assert!(error.contains("--auto"), "{error}");
}

#[test]
fn full_access_from_the_environment_is_refused_like_a_flag() {
    let _env = lock_test_env();
    for name in ["CODEWHALE_YOLO", "DEEPSEEK_YOLO"] {
        let mut machine = Machine::new(Some(ASK_ONLY), "");
        let _yolo = EnvVarGuard::set(name, "1");
        machine.config.yolo = Some(true);
        let error = machine.refusal(ExecPostureRequest::default());
        assert!(error.contains("CODEWHALE_YOLO"), "{error}");
    }
}

#[test]
fn saved_full_access_is_held_to_the_policy() {
    let _env = lock_test_env();
    let mut machine = Machine::new(Some(ASK_ONLY), "");
    machine.config.yolo = Some(true);
    let posture = machine
        .resolve(ExecPostureRequest::default())
        .expect("a saved setting does not stop the run");
    assert!(!posture.auto_mode);
    assert_eq!(posture.notices.len(), 1);
    assert_eq!(machine.config.yolo, None);
}

#[test]
fn stricter_flags_are_always_accepted() {
    let _env = lock_test_env();
    for permission_mode in [PermissionMode::Plan, PermissionMode::Ask] {
        let mut machine = Machine::new(
            Some(ASK_ONLY),
            "approval_policy = 'on-request'\nsandbox_mode = 'workspace-write'\n",
        );
        let posture = machine
            .resolve(ExecPostureRequest {
                permission_mode: Some(permission_mode),
                sandbox: Some("read-only".into()),
                ..ExecPostureRequest::default()
            })
            .expect("stricter than the policy");
        assert_eq!(posture.permission_mode, Some(permission_mode));
        assert!(posture.notices.is_empty());
        assert_eq!(machine.config.sandbox_mode.as_deref(), Some("read-only"));
    }
}

#[test]
fn fleet_workers_are_held_to_the_policy_with_a_notice() {
    let _env = lock_test_env();
    for external_agent in [false, true] {
        let mut machine = Machine::new(Some(ASK_ONLY), "");
        let posture = machine
            .resolve(ExecPostureRequest {
                external_agent,
                fleet_worker: true,
                ..auto()
            })
            .expect("a worker keeps running");
        assert!(!posture.auto_mode);
        assert_eq!(posture.permission_mode, None);
        assert!(!posture.allow_sandbox_elevation);
        assert_eq!(posture.notices.len(), 1);
        assert!(posture.notices[0].contains("--auto"));
    }
}

#[test]
fn a_fleet_worker_stays_in_an_allowed_sandbox() {
    let _env = lock_test_env();
    let request = ExecPostureRequest {
        fleet_worker: true,
        ..auto()
    };
    let mut machine = Machine::new(Some(WORKSPACE_ONLY), "");
    let posture = machine
        .resolve(request.clone())
        .expect("a worker keeps running");
    assert!(posture.auto_mode);
    assert_eq!(posture.sandbox.as_deref(), Some("workspace-write"));
    assert_eq!(
        machine.config.sandbox_mode.as_deref(),
        Some("workspace-write")
    );
    assert_eq!(posture.notices.len(), 1);

    let external = Machine::new(Some(WORKSPACE_ONLY), "")
        .resolve(ExecPostureRequest {
            external_agent: true,
            ..request
        })
        .expect("a worker keeps running");
    assert!(!external.auto_mode);
}

#[test]
fn holding_a_worker_keeps_the_stricter_sandbox_it_asked_for() {
    let _env = lock_test_env();
    let mut machine = Machine::new(Some(ASK_ONLY), "");
    let posture = machine
        .resolve(ExecPostureRequest {
            sandbox: Some("read-only".into()),
            fleet_worker: true,
            ..auto()
        })
        .expect("a worker keeps running");
    assert!(!posture.auto_mode);
    assert_eq!(machine.config.sandbox_mode.as_deref(), Some("read-only"));
}

fn saved_full_access(shell_off: bool) -> Machine {
    let mut machine = if shell_off {
        Machine::new(None, "allow_shell = false\n")
    } else {
        Machine::new(Some(WORKSPACE_ONLY), "")
    };
    machine.config.approval_policy = Some("full-access".into());
    machine.config.sandbox_mode = Some("workspace-write".into());
    machine
}

fn another_agent() -> ExecPostureRequest {
    ExecPostureRequest {
        external_agent: true,
        ..ExecPostureRequest::default()
    }
}

#[test]
fn another_agent_is_refused_on_saved_permissions_past_the_policy() {
    let _env = lock_test_env();
    for request in [
        another_agent(),
        ExecPostureRequest {
            sandbox: Some("read-only".into()),
            ..another_agent()
        },
    ] {
        for saved_yolo in [None, Some(true)] {
            for shell_off in [false, true] {
                let mut machine = saved_full_access(shell_off);
                machine.config.yolo = saved_yolo;
                let error = machine.refusal(request.clone());
                assert!(error.contains("--agent"), "{error}");
                assert!(
                    error.contains("approval_policy = \"full-access\""),
                    "{error}"
                );
            }
        }
    }
    for shell_off in [false, true] {
        let posture = saved_full_access(shell_off)
            .resolve(ExecPostureRequest {
                permission_mode: Some(PermissionMode::Ask),
                ..another_agent()
            })
            .expect("a stricter flag is inside the policy");
        assert_eq!(posture.permission_mode, Some(PermissionMode::Ask));
        assert!(posture.notices.is_empty());
        assert_eq!(
            saved_full_access(shell_off)
                .resolve(ExecPostureRequest::default())
                .expect("a native run keeps its configured sandbox"),
            ExecPosture::default()
        );
    }
}

#[test]
fn a_fleet_worker_for_another_agent_is_held_to_ask_over_saved_full_access() {
    let _env = lock_test_env();
    let worker = ExecPostureRequest {
        fleet_worker: true,
        ..another_agent()
    };
    for (request, flag) in [
        (worker.clone(), "approval_policy = \"full-access\""),
        (
            ExecPostureRequest {
                auto: true,
                ..worker.clone()
            },
            "--auto",
        ),
        (
            ExecPostureRequest {
                permission_mode: Some(PermissionMode::FullAccess),
                ..worker.clone()
            },
            "--permission-mode full-access",
        ),
    ] {
        for shell_off in [false, true] {
            let mut machine = saved_full_access(shell_off);
            let posture = machine
                .resolve(request.clone())
                .expect("a worker keeps running");
            assert_eq!(posture.notices.len(), 1, "{:?}", posture.notices);
            assert!(posture.notices[0].contains(flag), "{:?}", posture.notices);
            assert_eq!(
                resolve_external_agent_posture(
                    posture.permission_mode,
                    posture.auto_mode,
                    &machine.config
                ),
                ("ask", "agent"),
                "{flag}"
            );
        }
    }
}

#[test]
fn another_agent_only_plans_where_the_policy_is_read_only() {
    let _env = lock_test_env();
    let machine = || {
        Machine::new(
            Some("allowed_sandbox_modes = ['read-only']\n"),
            "sandbox_mode = 'read-only'\napproval_policy = 'on-request'\n",
        )
    };
    let error = machine().refusal(another_agent());
    assert!(
        error.contains("--agent")
            && error.contains("read-only")
            && !error.contains("approval_policy"),
        "{error}"
    );
    let mut worker = machine();
    let posture = worker
        .resolve(ExecPostureRequest {
            fleet_worker: true,
            ..another_agent()
        })
        .expect("a worker keeps running");
    assert_eq!(
        resolve_external_agent_posture(posture.permission_mode, posture.auto_mode, &worker.config),
        ("ask", "plan")
    );
}

#[test]
fn a_combined_request_names_the_flag_that_breaks_the_policy() {
    let _env = lock_test_env();
    for (permission_mode, sandbox, named, other) in [
        (
            PermissionMode::AcceptEdits,
            "read-only",
            "--permission-mode accept-edits",
            "--sandbox",
        ),
        (
            PermissionMode::AutoReview,
            "workspace-write",
            "--permission-mode auto-review",
            "--sandbox",
        ),
        (
            PermissionMode::Ask,
            "danger-full-access",
            "--sandbox danger-full-access",
            "--permission-mode",
        ),
    ] {
        let request = ExecPostureRequest {
            permission_mode: Some(permission_mode),
            sandbox: Some(sandbox.into()),
            ..ExecPostureRequest::default()
        };
        let error = Machine::new(Some(ASK_ONLY), "").refusal(request.clone());
        assert!(error.contains(named) && !error.contains(other), "{error}");
        assert!(error.contains("on-request"), "{error}");

        let posture = Machine::new(Some(ASK_ONLY), "")
            .resolve(ExecPostureRequest {
                fleet_worker: true,
                ..request
            })
            .expect("a worker keeps running");
        assert_eq!(posture.notices.len(), 1, "{:?}", posture.notices);
        assert!(posture.notices[0].contains(named), "{:?}", posture.notices);
        assert!(!posture.notices[0].contains(other), "{:?}", posture.notices);
    }
}

#[test]
fn holding_a_worker_keeps_the_stricter_permission_mode_it_asked_for() {
    let _env = lock_test_env();
    for permission_mode in [PermissionMode::Plan, PermissionMode::Ask] {
        for external_agent in [false, true] {
            for (sandbox, allow_sandbox_elevation, flag) in [
                (
                    Some("danger-full-access".to_string()),
                    false,
                    "--sandbox danger-full-access",
                ),
                (None, true, "--allow-sandbox-elevation"),
            ] {
                let mut machine = Machine::new(None, "approval_policy = 'accept-edits'\n");
                let posture = machine
                    .resolve(ExecPostureRequest {
                        permission_mode: Some(permission_mode),
                        sandbox,
                        allow_sandbox_elevation,
                        external_agent,
                        fleet_worker: true,
                        ..ExecPostureRequest::default()
                    })
                    .expect("a worker keeps running");
                assert_eq!(posture.permission_mode, Some(permission_mode), "{flag}");
                assert!(!posture.auto_mode && !posture.allow_sandbox_elevation);
                assert_ne!(posture.sandbox.as_deref(), Some("danger-full-access"));
                assert_ne!(
                    machine.config.sandbox_mode.as_deref(),
                    Some("danger-full-access")
                );
                assert_eq!(posture.notices.len(), 1, "{:?}", posture.notices);
                assert!(posture.notices[0].contains(flag), "{:?}", posture.notices);
            }
        }
    }
}

#[test]
fn a_managed_shell_switch_continues_without_shell_and_refuses_another_agent() {
    let _env = lock_test_env();
    let mut machine = Machine::new(None, "allow_shell = false\n");
    let posture = machine.resolve(auto()).expect("approvals are not managed");
    assert!(posture.auto_mode);
    assert_eq!(posture.notices.len(), 1);
    assert!(!machine.config.allow_shell_for_run(posture.auto_mode));

    let external = ExecPostureRequest {
        external_agent: true,
        ..auto()
    };
    let error = Machine::new(None, "allow_shell = false\n").refusal(external.clone());
    assert!(error.contains("--auto"), "{error}");
    let held = Machine::new(None, "allow_shell = false\n")
        .resolve(ExecPostureRequest {
            fleet_worker: true,
            ..external
        })
        .expect("a worker keeps running");
    assert!(!held.auto_mode);
}

#[test]
fn runs_the_policy_allows_are_unchanged() {
    let _env = lock_test_env();
    for (requirements, managed) in [
        (None, ""),
        (
            Some(
                "allowed_approval_policies = ['ask', 'accept-edits', 'auto-review', 'full-access']\n",
            ),
            "",
        ),
        (None, "approval_policy = 'full-access'\n"),
    ] {
        for (request, flag) in loosening_requests() {
            for (external_agent, fleet_worker) in [(false, false), (true, false), (false, true)] {
                let mut machine = Machine::new(requirements, managed);
                let posture = machine
                    .resolve(ExecPostureRequest {
                        external_agent,
                        fleet_worker,
                        ..request.clone()
                    })
                    .expect(flag);
                assert_eq!(
                    posture,
                    ExecPosture {
                        auto_mode: request.auto
                            || request.full_access
                            || request.permission_mode == Some(PermissionMode::FullAccess),
                        permission_mode: request.permission_mode,
                        sandbox: request.sandbox.clone(),
                        allow_sandbox_elevation: request.allow_sandbox_elevation,
                        notices: Vec::new(),
                    },
                    "{flag}"
                );
                assert_eq!(machine.config.sandbox_mode, request.sandbox, "{flag}");
            }
        }
    }
}

#[test]
fn plain_runs_and_saved_full_access_are_unchanged_without_a_policy() {
    let _env = lock_test_env();
    let mut machine = Machine::new(None, "");
    assert_eq!(
        machine
            .resolve(ExecPostureRequest::default())
            .expect("plain run"),
        ExecPosture::default()
    );
    machine.config.yolo = Some(true);
    let posture = machine
        .resolve(ExecPostureRequest::default())
        .expect("saved full access");
    assert!(posture.auto_mode);
    assert!(posture.notices.is_empty());
    assert_eq!(machine.config.yolo, Some(true));
    let error = machine.refusal(ExecPostureRequest {
        permission_mode: Some(PermissionMode::Ask),
        ..ExecPostureRequest::default()
    });
    assert!(error.contains("cannot be combined"), "{error}");
}

#[test]
fn launch_flags_map_to_the_checked_request() {
    use clap::Parser;

    let _env = lock_test_env();
    let _capture = EnvVarGuard::remove("CODEWHALE_FLEET_CAPTURE_ID");
    let request = |argv: &[&str]| {
        let cli = crate::Cli::try_parse_from(argv).expect("exec arguments");
        let Some(crate::Commands::Exec(args)) = &cli.command else {
            panic!("expected exec command");
        };
        ExecPostureRequest::from_launch(&cli, args)
    };
    let person = request(&[
        "codewhale",
        "exec",
        "--auto",
        "--sandbox",
        "read-only",
        "hi",
    ]);
    assert!(person.auto && !person.fleet_worker && !person.external_agent);
    assert_eq!(person.sandbox.as_deref(), Some("read-only"));
    let worker = request(&["codewhale", "exec", "--auto", "--parent-death-watch", "hi"]);
    assert!(worker.fleet_worker);
    let agent = request(&["codewhale", "exec", "--agent", "opencode", "--auto", "hi"]);
    assert!(agent.external_agent);
}
