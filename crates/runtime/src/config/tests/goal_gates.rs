use anyhow::Result;

use super::*;

#[test]
fn goal_gate_policy_defaults_off_and_loads_opt_ins() -> Result<()> {
    let config: Config = toml::from_str("")?;
    let options = config.goal_gate_options();
    assert!(!options.any());
    assert!(!options.after_verify);
    assert!(!options.needs_input);
    assert!(!options.deferred);
    assert!(!options.stalled);
    config.validate()?;

    let config: Config = toml::from_str(
        r#"
[goal]
complete_judge = true
blocked_judge = true
after_verify = true
after_verify_stage = "security"
needs_input = true
deferred = true
stalled = true
max_judge_attempts = 3
max_gate_rounds = 7
judge_timeout_seconds = 120
stalled_max_cycles = 4
"#,
    )?;
    config.validate()?;
    let options = config.goal_gate_options();
    assert!(options.complete_judge && options.blocked_judge && options.after_verify);
    assert_eq!(options.after_verify_stage, "security");
    assert!(options.needs_input && options.deferred && options.stalled);
    assert_eq!(options.max_judge_attempts, Some(3));
    assert_eq!(options.max_gate_rounds, Some(7));
    assert_eq!(options.judge_timeout_seconds, Some(120));
    assert_eq!(options.stalled_max_cycles, Some(4));
    Ok(())
}

#[test]
fn goal_gate_policy_rejects_invalid_config() {
    for body in [
        "[goal]\nafter_verify_stage = \"unknown\"\n",
        "[goal]\nafter_verify = true\nafter_verify_stage = \"custom\"\n",
        "[goal]\nmax_judge_attempts = 0\n",
        "[goal]\nmax_gate_rounds = 999\n",
        "[goal]\njudge_timeout_seconds = 0\n",
        "[goal]\nstalled_max_cycles = 99\n",
    ] {
        let config: Config = toml::from_str(body).expect("valid toml");
        assert!(config.validate().is_err(), "must reject {body}");
    }
}
