use super::*;

/// A refused `ReplaceFileW` is retried only when the destination is being
/// held, never when the platform is refusing the write itself.
///
/// 1175 is the one this module was reported against: `ReplaceFileW` cannot
/// displace a destination that another handle has open without
/// `FILE_SHARE_DELETE`, so `/config pet_mode --save` answered
/// "无法删除要被替换的文件。(os error 1175)" for a write it could have made a
/// moment later.
#[cfg(windows)]
#[test]
fn only_a_held_destination_is_retried() {
    for code in [5, 32, 33, 1175] {
        assert!(
            settings_replace_is_transient(&std::io::Error::from_raw_os_error(code)),
            "os error {code} is contention and must be retried"
        );
    }
    for code in [2, 3, 112, 87] {
        assert!(
            !settings_replace_is_transient(&std::io::Error::from_raw_os_error(code)),
            "os error {code} is not contention and must surface at once"
        );
    }
}

/// The shared guard, under this module's historical name.
///
/// It was a byte-for-byte copy of `EnvVarGuard` until #5359 gave the shared
/// one a second job: recording which variables a test actually redirected,
/// so state-path resolution can tell a sealed environment from a test that
/// holds the lock for unrelated reasons. A private copy silently opts every
/// caller here out of that record.
use crate::test_support::EnvVarGuard as EnvVarRestore;

/// The override detector names the same winner `apply_env_overrides`
/// applies: `NO_ANIMATIONS` is first in precedence and is environment,
/// not terminal, authority.
#[test]
fn low_motion_override_detector_agrees_with_env_overlay() {
    let _lock = crate::test_support::lock_test_env();
    let _no_animations = crate::test_support::EnvVarGuard::set("NO_ANIMATIONS", "1");

    let detected = detect_low_motion_override();
    assert_eq!(detected, Some(MotionOverride::NoAnimationsEnv));
    assert!(detected.is_some_and(MotionOverride::is_environment));
    assert_eq!(detected.map(MotionOverride::label), Some("NO_ANIMATIONS"));

    let mut settings = Settings::default();
    assert!(!settings.low_motion);
    settings.apply_env_overrides();
    assert!(settings.low_motion, "the overlay forces low motion on");
    assert!(!settings.fancy_animations);
}

// -----------------------------------------------------------------------
// Cross-process settings integrity
// -----------------------------------------------------------------------
//
// The in-process mutex says nothing about a *second* Codewhale process on
// the same home directory — a second TUI, `codewhale exec`, the runtime HTTP
// surface in another instance. Two of those doing load/modify/save at once
// is the same last-save-wins bug the in-process lock was added to prevent,
// and no amount of thread-based testing can observe it: threads share the
// mutex that makes the bug impossible. These regressions therefore drive a
// real child process.
//
// The child is this same test binary, re-invoked with `--ignored --exact`
// on the helper below. It inherits the sealed `HOME`/`CODEWHALE_HOME`
// through its environment, so both processes resolve the same
// `settings.toml`.

/// Selects which child behavior [`settings_cross_process_child_helper`] runs.
const CHILD_ROLE_ENV: &str = "CODEWHALE_TEST_SETTINGS_CHILD_ROLE";
/// Path of the parent↔child handshake file. Its meaning is per-role: the
/// slow writer *creates* it once its transaction is open; the reader *waits*
/// for it as a stop signal.
const CHILD_SIGNAL_ENV: &str = "CODEWHALE_TEST_SETTINGS_CHILD_SIGNAL";
/// Where the child writes what it observed, for the parent to assert on.
const CHILD_RESULT_ENV: &str = "CODEWHALE_TEST_SETTINGS_CHILD_RESULT";

/// The other process in the cross-process regressions.
///
/// Ignored so a normal `cargo test` never runs it directly; the parent tests
/// invoke it explicitly with `--ignored --exact`. With no role set it is a
/// no-op, so an accidental `--ignored` sweep stays green.
#[test]
#[ignore = "spawned as a child process by the cross-process settings regressions"]
fn settings_cross_process_child_helper() {
    use std::time::{Duration, Instant};

    let Ok(role) = std::env::var(CHILD_ROLE_ENV) else {
        return;
    };
    // Under `cfg(test)` the settings path only honors the real environment
    // for a thread that holds this lock; without it the child would resolve
    // the isolated per-process test root and never touch the parent's file.
    // The child is a fresh process, so the acquisition is uncontended.
    let _env_lock = crate::test_support::lock_test_env();
    let inherited_home = std::env::var_os("CODEWHALE_HOME")
        .expect("settings child needs an inherited Codewhale home");
    let _state_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", inherited_home);
    let signal =
        PathBuf::from(std::env::var(CHILD_SIGNAL_ENV).expect("child helper needs a signal path"));

    match role.as_str() {
        // Hold the settings critical section open across a visible delay, so
        // the parent's transaction is guaranteed to arrive while this one is
        // mid-flight.
        "slow-writer" => {
            with_settings_transaction(|transaction| {
                let mut settings = transaction.load()?;
                settings.default_mode = "plan".to_string();
                // Announce *after* the read: from here on, any parent write
                // that is not excluded by the lock will be lost by the save
                // below.
                std::fs::write(&signal, b"loaded").expect("write the handshake file");
                std::thread::sleep(Duration::from_millis(1_500));
                transaction.save(&settings)
            })
            .expect("the child transaction must commit");
        }
        // Read the raw file as fast as possible while the parent rewrites
        // it, and report how many reads were torn.
        "reader" => {
            let result =
                PathBuf::from(std::env::var(CHILD_RESULT_ENV).expect("reader needs a result path"));
            let path = Settings::path().expect("resolve the shared settings path");
            let ready = result.with_extension("ready");
            let deadline = Instant::now() + Duration::from_secs(60);
            let (mut reads, mut torn) = (0_u64, 0_u64);

            // A ready marker must mean that the reader has actually run.
            // On Windows the child can otherwise create the marker, lose
            // its time slice, and perform no reads before the parent
            // completes every write and signals it to stop.
            loop {
                assert!(
                    Instant::now() < deadline,
                    "reader did not observe the seeded settings file"
                );
                match std::fs::read_to_string(&path) {
                    Ok(raw) if !raw.is_empty() && toml::from_str::<toml::Value>(&raw).is_ok() => {
                        reads += 1;
                        break;
                    }
                    Ok(_) | Err(_) => std::thread::yield_now(),
                }
            }
            std::fs::write(&ready, b"ready").expect("announce that the reader is ready");

            while !path_exists_for_test(&signal) && Instant::now() < deadline {
                let Ok(raw) = std::fs::read_to_string(&path) else {
                    // The file legitimately does not exist yet.
                    continue;
                };
                reads += 1;
                // Both failure shapes a truncate-then-write produces: the
                // momentarily empty file, and a prefix that stops mid-value.
                if raw.is_empty() || toml::from_str::<toml::Value>(&raw).is_err() {
                    torn += 1;
                }
            }
            std::fs::write(&result, format!("{reads} {torn}")).expect("write the result file");
        }
        other => panic!("unknown child role {other}"),
    }
}

fn path_exists_for_test(path: &Path) -> bool {
    std::fs::metadata(path).is_ok()
}

/// Spawn this test binary as a child running the helper above in `role`.
fn spawn_settings_child(
    role: &str,
    home: &Path,
    signal: &Path,
    result: Option<&Path>,
) -> std::process::Child {
    let mut command = std::process::Command::new(
        std::env::current_exe().expect("the test binary path is the child program"),
    );
    command
        .arg("settings::tests::settings_cross_process_child_helper")
        .args(["--exact", "--ignored", "--test-threads", "1"])
        .env(CHILD_ROLE_ENV, role)
        .env(CHILD_SIGNAL_ENV, signal)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("CODEWHALE_HOME", home.join(".codewhale"))
        .env_remove("DEEPSEEK_CONFIG_PATH")
        .env_remove("CODEWHALE_CONFIG_PATH")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(result) = result {
        command.env(CHILD_RESULT_ENV, result);
    }
    command.spawn().expect("spawn the settings child process")
}

fn seal_settings_home_for_test(home: &Path) -> Vec<crate::test_support::EnvVarGuard> {
    use crate::test_support::EnvVarGuard;
    vec![
        EnvVarGuard::set("HOME", home),
        EnvVarGuard::set("USERPROFILE", home),
        EnvVarGuard::set("CODEWHALE_HOME", home.join(".codewhale")),
        EnvVarGuard::remove("DEEPSEEK_CONFIG_PATH"),
        EnvVarGuard::remove("CODEWHALE_CONFIG_PATH"),
    ]
}

fn wait_for_file(path: &Path, what: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !path_exists_for_test(path) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what} at {}",
            path.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Two processes mutating **disjoint** fields must both survive.
///
/// The child opens a transaction, reads the pre-image, announces itself, and
/// only then saves `default_mode`. The parent's `max_history` write arrives
/// squarely inside that window. Without the cross-process lock the parent
/// loads the same pre-image, saves, and is then overwritten wholesale by the
/// child's later save — `max_history` silently reverts. With the lock the
/// parent waits, re-reads the child's committed value, and both fields land.
#[test]
fn two_processes_mutating_disjoint_fields_do_not_last_save_wins() {
    let _lock = crate::test_support::lock_test_env();
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _env = seal_settings_home_for_test(tmp.path());

    // A real pre-image, so "whichever saves last wins" has something to
    // revert rather than a fresh file.
    Settings::transact(|settings| settings.set("max_history", "100"))
        .expect("seed the settings file");
    let signal = tmp.path().join("child-transaction-open");

    let mut child = spawn_settings_child("slow-writer", tmp.path(), &signal, None);
    wait_for_file(&signal, "the child's open transaction");

    // The child is mid-transaction right now. This must block, not race.
    Settings::transact(|settings| settings.set("max_history", "321"))
        .expect("the parent write must land once the child releases the lock");

    let status = child.wait().expect("await the child process");
    assert!(status.success(), "the child transaction must succeed");

    let settled = Settings::load_persisted().expect("reload the shared settings");
    assert_eq!(
        settled.default_mode, "plan",
        "the child's field must survive the parent's whole-file save"
    );
    assert_eq!(
        settled.max_input_history, 321,
        "the parent's field must survive the child's whole-file save"
    );
}

/// A concurrent reader must never observe a half-written `settings.toml`.
///
/// `fs::write` truncates before it writes, so any other process reading at
/// the wrong moment sees an empty file or a prefix that stops mid-value —
/// and parses it as a settings file that is simply missing everything past
/// the tear. Writing to an adjacent temp file and renaming makes the swap
/// atomic: a reader sees either the whole old file or the whole new one.
#[test]
fn concurrent_readers_never_observe_a_truncated_settings_file() {
    let _lock = crate::test_support::lock_test_env();
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _env = seal_settings_home_for_test(tmp.path());

    // Make the file big enough that a non-atomic write has a real window.
    // A short file can be written in one syscall and hide the bug.
    Settings::transact(|settings| {
        settings.pinned_models = (0..400)
            .map(|index| PinnedModel {
                provider: "deepseek".to_string(),
                model: format!("pinned-model-{index:04}"),
                label: Some(format!("Pinned model {index:04}")),
            })
            .collect();
        Ok(())
    })
    .expect("seed a large settings file");

    let stop = tmp.path().join("reader-stop");
    let result = tmp.path().join("reader-result");
    let ready = result.with_extension("ready");
    let mut child = spawn_settings_child("reader", tmp.path(), &stop, Some(&result));
    wait_for_file(&ready, "the settings reader to become ready");

    for index in 0..150 {
        Settings::transact(|settings| settings.set("max_history", &(100 + index).to_string()))
            .expect("the parent write must land");
    }

    std::fs::write(&stop, b"stop").expect("signal the reader to stop");
    let status = child.wait().expect("await the reader process");
    assert!(status.success(), "the reader must exit cleanly");

    let observed = std::fs::read_to_string(&result).expect("read the reader's report");
    let mut parts = observed.split_whitespace();
    let reads: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let torn: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    assert!(
        reads > 0,
        "the reader observed nothing, so it proves nothing (report: {observed:?})"
    );
    assert_eq!(
        torn, 0,
        "{torn} of {reads} concurrent reads saw a truncated or unparseable settings file"
    );
}

#[test]
fn focus_texture_defaults_off_and_validates() {
    let mut settings = Settings::default();
    assert_eq!(settings.focus_texture, "off");

    settings.set("focus_texture", "scrim").unwrap();
    assert_eq!(settings.focus_texture, "scrim");
    settings.set("texture", "grain").unwrap();
    assert_eq!(settings.focus_texture, "grain");
    settings.set("focus_texture", " OFF ").unwrap();
    assert_eq!(settings.focus_texture, "off");

    let err = settings.set("focus_texture", "static").unwrap_err();
    assert!(err.to_string().contains("off, scrim, or grain"));
}

#[test]
fn agent_quota_keys_validate_cap_and_never_echo_the_value() {
    let mut settings = Settings::default();
    settings.set("agents.quota.claude", "on").unwrap();
    settings
        .set("agents.quota.claude.consent", "granted")
        .unwrap();
    assert!(settings.agents.quota("claude").enabled);
    assert!(settings.agents.quota("claude").consented_at.is_some());

    let secret = "sk-do-not-echo";
    for (key, value) in [
        ("agents.quota.claude", secret),
        ("agents.quota.claude.consent", secret),
        ("agents.quota.Claude", "on"),
        ("agents.quota.", "on"),
    ] {
        let err = settings.set(key, value).unwrap_err().to_string();
        assert!(!err.contains(secret), "{err}");
    }

    settings.set("agents.quota.claude", "off").unwrap();
    settings
        .set("agents.quota.claude.consent", "revoked")
        .unwrap();
    assert!(settings.agents.is_empty(), "a default entry is removed");

    for index in 0..MAX_AGENT_QUOTA_ENTRIES {
        settings
            .set(&format!("agents.quota.agent-{index}"), "on")
            .unwrap();
    }
    let err = settings.set("agents.quota.one-more", "on").unwrap_err();
    assert!(err.to_string().contains("would exceed"), "{err}");
    settings.set("agents.quota.agent-0", "off").unwrap();
    settings.set("agents.quota.one-more", "on").unwrap();
    assert_eq!(settings.agents.quota.len(), MAX_AGENT_QUOTA_ENTRIES);
}

#[test]
fn retired_ocean_treatment_folds_into_the_underwater_theme() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    std::fs::write(&path, "theme = \"light\"\nocean_treatment = \"deepsea\"\n")
        .expect("legacy settings");

    let settings = Settings::load_persisted_from_candidates(Some(path.clone()), None, None)
        .expect("legacy setting must remain readable");
    assert_eq!(
        settings.theme, "underwater",
        "the persisted painted field is the user-visible fact; it becomes the theme"
    );

    settings
        .save_to_path(&path)
        .expect("save normalized settings");
    let saved = std::fs::read_to_string(&path).expect("read normalized settings");
    assert!(
        !saved.contains("ocean_treatment"),
        "the retired key must not be written back: {saved}"
    );
    assert!(saved.contains("theme = \"underwater\""), "{saved}");
}

#[test]
fn flat_ocean_treatment_leaves_the_theme_alone_and_is_dropped() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    std::fs::write(&path, "theme = \"light\"\nocean_treatment = \"flat\"\n")
        .expect("legacy settings");

    let settings = Settings::load_persisted_from_candidates(Some(path.clone()), None, None)
        .expect("legacy setting must remain readable");
    assert_eq!(
        settings.theme, "light",
        "flat never opted into a painted field"
    );

    settings
        .save_to_path(&path)
        .expect("save normalized settings");
    let saved = std::fs::read_to_string(&path).expect("read normalized settings");
    assert!(!saved.contains("ocean_treatment"), "{saved}");
    assert!(saved.contains("theme = \"light\""), "{saved}");
}

#[test]
fn work_surface_compact_defaults_to_one_row_and_saves_an_explicit_choice() {
    let mut settings: Settings = toml::from_str("work_surface_placement = 'top'").unwrap();
    assert!(settings.work_surface_compact);
    for (value, expected) in [("off", false), ("on", true)] {
        settings.set("work_surface_compact", value).unwrap();
        let body = toml::to_string(&settings).unwrap();
        let restored: Settings = toml::from_str(&body).unwrap();
        assert_eq!(restored.work_surface_compact, expected);
        assert_eq!(restored.work_surface_placement, "top");
    }
    assert!(settings.set("work_surface_compact", "maybe").is_err());
    assert!(settings.work_surface_compact);
}

#[test]
fn work_surface_placement_persists_all_placements_with_top_default() {
    let mut settings = Settings::default();
    assert_eq!(settings.work_surface_placement, "top");

    for placement in ["bottom", "top", "left", "right", "off"] {
        settings
            .set("work_surface_placement", placement)
            .expect("valid placement");
        assert_eq!(settings.work_surface_placement, placement);
        let body = toml::to_string(&settings).expect("serialize settings");
        let restored: Settings = toml::from_str(&body).expect("restore settings");
        assert_eq!(restored.work_surface_placement, placement);
        assert!(restored.work_surface_top_migrated && restored.work_surface_bottom_migrated);
    }

    let err = settings
        .set("work_surface_placement", "diagonal")
        .expect_err("nonsense placement");
    assert!(err.to_string().contains("top, bottom, left, right, or off"));
    assert_eq!(settings.work_surface_placement, "off");
}

#[test]
fn rail_panel_persists_every_dock_panel_and_folds_pinned_into_tasks() {
    let mut settings = Settings::default();
    assert_eq!(settings.rail_panel, "tasks");

    // Every panel the dock cycles through must survive `set` and a
    // settings.toml round trip — including an empty Terminal view.
    for panel in [
        "tasks",
        "agents",
        "background",
        "terminal",
        "files",
        "notepad",
        "context",
        "git",
        "price",
    ] {
        settings.set("rail_panel", panel).expect("valid panel");
        assert_eq!(settings.rail_panel, panel);
        let body = toml::to_string(&settings).expect("serialize settings");
        let restored: Settings = toml::from_str(&body).expect("restore settings");
        assert_eq!(restored.rail_panel, panel);
    }

    // `pinned` stays accepted as a setting word but persists as the
    // canonical tasks view, matching the load-time migration.
    settings.set("rail_panel", "agents").expect("reset panel");
    settings.set("rail_panel", "pinned").expect("pinned alias");
    assert_eq!(settings.rail_panel, "tasks");

    let err = settings
        .set("rail_panel", "auto")
        .expect_err("auto-collapse was dropped with the legacy sidebar");
    assert!(
        err.to_string().contains(
            "tasks, agents, background, terminal, files, notepad, context, git, or price"
        )
    );
    assert_eq!(settings.rail_panel, "tasks");
}

#[test]
fn work_surface_drag_sizes_round_trip_with_bounded_values() {
    let mut settings = Settings::default();
    settings.set("work_surface_top_height", "9").unwrap();
    settings.set("work_surface_side_width", "54").unwrap();
    let body = toml::to_string(&settings).expect("serialize settings");
    let restored: Settings = toml::from_str(&body).expect("restore settings");
    assert_eq!(restored.work_surface_top_height, 9);
    assert_eq!(restored.work_surface_side_width, 54);
    settings.set("work_surface_top_height", "40").unwrap();
    settings.set("work_surface_side_width", "120").unwrap();
    assert_eq!(settings.work_surface_top_height, 40);
    assert_eq!(settings.work_surface_side_width, 120);
    assert!(settings.set("work_surface_top_height", "41").is_err());
    assert!(settings.set("work_surface_top_height", "4").is_err());
    assert!(settings.set("work_surface_side_width", "121").is_err());
    assert!(settings.set("work_surface_side_width", "25").is_err());
}

#[test]
fn explicit_permission_postures_survive_reload_without_migration_markers() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    Settings::transact(|settings| settings.set("permission_posture", "ask"))
        .expect("pick Ask on a new install");
    let fresh = Settings::load().expect("reload new settings");
    assert_eq!(fresh.permission_posture.as_deref(), Some("ask"));

    for posture in ["ask", "accept-edits", "auto-review", "full-access"] {
        std::fs::write(
            &settings_path,
            format!("permission_posture = \"{posture}\"\n"),
        )
        .expect("preexisting settings");
        let loaded = Settings::load().expect("load preexisting settings");
        assert_eq!(loaded.permission_posture.as_deref(), Some(posture));
    }

    Settings::transact(|settings| settings.set("permission_posture", "ask"))
        .expect("pick Ask after another posture");
    let reloaded = Settings::load().expect("reload settings");
    assert_eq!(reloaded.permission_posture.as_deref(), Some("ask"));
}

#[test]
fn whale_name_and_color_persist_validate_and_clear() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));
    std::fs::write(&settings_path, "calm_mode = false\n").expect("old settings");
    let old = Settings::load().expect("a file without whale keys loads");
    assert!(!old.calm_mode);
    assert_eq!(
        (old.whale_name.as_deref(), old.whale_color.as_deref()),
        (None, None)
    );
    assert!(!old.is_set("whale_name"));

    Settings::transact(|settings| {
        settings.set("whale_name", "  Moby   Dick ")?;
        settings.set("whale_color", "#7FB2E0")
    })
    .expect("save identity");
    let saved = Settings::load().expect("reload");
    assert_eq!(saved.whale_name.as_deref(), Some("Moby Dick"));
    assert_eq!(saved.whale_color.as_deref(), Some("#7fb2e0"));
    assert_eq!(saved.value("whale_color").as_deref(), Some("#7fb2e0"));
    assert!(saved.is_set("whale_name") && !saved.calm_mode);

    for (key, value) in [
        ("whale_color", "blue"),
        ("whale_name", "Mo\u{202e}by"),
        ("whale_name", &"x".repeat(33)),
    ] {
        let error = Settings::transact(|settings| settings.set(key, value))
            .expect_err("rejected")
            .to_string();
        assert!(error.contains(key), "{error}");
    }
    assert_eq!(
        Settings::load().expect("reload").whale_name.as_deref(),
        Some("Moby Dick")
    );

    Settings::transact(|settings| {
        settings.set("whale_name", "")?;
        settings.set("whale_color", "default")
    })
    .expect("clear identity");
    let cleared = std::fs::read_to_string(&settings_path).expect("read");
    assert!(!cleared.contains("whale_"), "{cleared}");
}

#[test]
fn thinking_shows_by_default_and_a_saved_choice_survives_reload_and_other_saves() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let absent = Settings::load().expect("load without a settings file");
    assert!(absent.show_thinking);
    assert!(!absent.thinking_default_expanded);
    assert!(!absent.is_set("show_thinking"));

    std::fs::write(&settings_path, "theme = \"light\"\n").expect("settings without the key");
    let unnamed = Settings::load().expect("load settings without the key");
    assert!(unnamed.show_thinking);
    assert!(!unnamed.is_set("show_thinking"));

    for saved in [false, true] {
        std::fs::write(&settings_path, format!("show_thinking = {saved}\n")).expect("saved choice");
        let loaded = Settings::load().expect("load the saved choice");
        assert_eq!(loaded.show_thinking, saved);
        assert!(loaded.is_set("show_thinking"));
        Settings::transact(|settings| settings.set("locale", "en")).expect("another save");
        let reloaded = Settings::load().expect("reload after another save");
        assert_eq!(reloaded.show_thinking, saved);
    }
}

#[test]
fn work_surface_migration_is_read_only_until_an_ordinary_save() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.toml");
    let _config = EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));
    assert_eq!(Settings::load().unwrap().work_surface_placement, "top");
    assert!(!path.exists());

    for (prior, expected) in [
        ("top", "top"),
        ("bottom", "top"),
        ("left", "left"),
        ("right", "right"),
        ("off", "off"),
        ("unknown", "top"),
    ] {
        for flag in [
            "",
            "work_surface_bottom_migrated = true\n",
            "work_surface_top_migrated = true\n",
        ] {
            let original = format!("work_surface_placement = \"{prior}\"\n{flag}");
            std::fs::write(&path, &original).unwrap();
            let settings = Settings::load().unwrap();
            let actual = if prior == "bottom" && flag.starts_with("work_surface_top_") {
                prior
            } else {
                expected
            };
            assert_eq!(settings.work_surface_placement, actual, "{original}");
            assert!(settings.work_surface_bottom_migrated && settings.work_surface_top_migrated);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        }
    }
    std::fs::write(&path, "work_surface_placement = \"bottom\"\n").unwrap();
    Settings::transact(|s| s.set("locale", "en")).unwrap();
    let saved: Settings = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.work_surface_placement, "top");
    assert!(saved.work_surface_bottom_migrated && saved.work_surface_top_migrated);
}

#[test]
fn work_surface_explicit_bottom_sticks_before_the_first_save() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("settings.toml");
    let _config = EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));
    Settings::transact(|s| {
        s.work_surface_placement = "bottom".into();
        Ok(())
    })
    .unwrap();
    assert_eq!(Settings::load().unwrap().work_surface_placement, "bottom");
    std::fs::write(&path, "work_surface_placement = \"bottom\"\n").unwrap();
    Settings::edit_persisted_key("work_surface_placement", Some("bottom")).unwrap();
    let saved: Settings = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(saved.work_surface_top_migrated && saved.work_surface_bottom_migrated);
    assert_eq!(Settings::load().unwrap().work_surface_placement, "bottom");
}

#[test]
fn settings_load_keeps_top_placement_chosen_after_the_bottom_migration() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    std::fs::write(
        &settings_path,
        "work_surface_placement = \"top\"\nwork_surface_bottom_migrated = true\n",
    )
    .expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");
    assert_eq!(loaded.work_surface_placement, "top");
}

#[test]
fn settings_load_migrates_unreadable_top_work_surface_height() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    let legacy =
        "work_surface_placement = \"top\"\nwork_surface_top_height = 2\nrail_panel = \"pinned\"\n";
    std::fs::write(&settings_path, legacy).expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    assert_eq!(loaded.work_surface_top_height, WORK_SURFACE_TOP_HEIGHT_MIN);
    assert_eq!(loaded.work_surface_placement, "top");
    assert!(loaded.work_surface_bottom_migrated);
    // `pinned` folded into the tasks view (2026-09-02 dock views).
    assert_eq!(loaded.rail_panel, "tasks");
    assert_eq!(
        std::fs::read_to_string(settings_path).expect("read unchanged settings"),
        legacy,
        "normalizing a legacy height at read time must not rewrite the user's file"
    );
}

#[test]
fn inline_diffs_default_full_and_persist_exactly_one_mode() {
    let mut settings = Settings::default();
    assert_eq!(settings.inline_diffs, "full");
    assert_eq!(
        InlineDiffMode::parse(&settings.inline_diffs),
        InlineDiffMode::Full
    );

    for mode in ["summary", "off", "full"] {
        settings.set("inline_diffs", mode).expect("valid mode");
        assert_eq!(settings.inline_diffs, mode);
        let body = toml::to_string(&settings).expect("serialize settings");
        let restored: Settings = toml::from_str(&body).expect("restore settings");
        assert_eq!(restored.inline_diffs, mode);
    }

    let error = settings
        .set("inline_diffs", "compact")
        .expect_err("unknown mode must not be guessed");
    assert!(error.to_string().contains("full, summary, or off"));
    assert_eq!(settings.inline_diffs, "full");
}

#[test]
fn inline_diff_external_paths_defaults_off_and_persists() {
    let mut settings = Settings::default();
    assert!(!settings.inline_diff_external_paths);

    settings
        .set("inline_diff_external_paths", "true")
        .expect("valid external paths opt-in");
    assert!(settings.inline_diff_external_paths);
    let restored: Settings =
        toml::from_str(&toml::to_string(&settings).expect("serialize settings"))
            .expect("restore settings");
    assert!(restored.inline_diff_external_paths);

    settings
        .set("external_paths", "false")
        .expect("alias accepts false");
    assert!(!settings.inline_diff_external_paths);
    assert!(settings.set("inline_diff_external_paths", "maybe").is_err());
    assert!(!settings.inline_diff_external_paths);
}

#[test]
fn thinking_highlight_is_independently_configurable_and_persisted() {
    let mut settings = Settings::default();
    assert!(settings.thinking_highlight);

    settings
        .set("thinking_highlight", "false")
        .expect("valid thinking highlight setting");
    assert!(!settings.thinking_highlight);

    let restored: Settings =
        toml::from_str(&toml::to_string(&settings).expect("serialize settings"))
            .expect("restore settings");
    assert!(!restored.thinking_highlight);
}

#[test]
fn thinking_default_expanded_is_opt_in_and_persisted() {
    let mut settings = Settings::default();
    assert!(!settings.thinking_default_expanded);

    settings
        .set("thinking_default_expanded", "true")
        .expect("valid thinking expansion setting");
    assert!(settings.thinking_default_expanded);

    let restored: Settings =
        toml::from_str(&toml::to_string(&settings).expect("serialize settings"))
            .expect("restore settings");
    assert!(restored.thinking_default_expanded);
}

#[test]
fn density_knobs_default_compact_and_persist() {
    let mut settings = Settings::default();
    assert_eq!(settings.thinking_preview_lines, 2);
    assert!(!settings.help_expand_groups);
    assert!(settings.pin_last_prompt);

    settings.set("thinking_preview_lines", "10").unwrap();
    settings.set("help_expand_groups", "true").unwrap();
    settings.set("pin_last_prompt", "false").unwrap();
    assert_eq!(settings.thinking_preview_lines, 10);
    assert!(settings.help_expand_groups);
    assert!(!settings.pin_last_prompt);

    let restored: Settings =
        toml::from_str(&toml::to_string(&settings).expect("serialize settings"))
            .expect("restore settings");
    assert_eq!(restored.thinking_preview_lines, 10);
    assert!(restored.help_expand_groups);
    assert!(!restored.pin_last_prompt);
}

/// Explicit animated baseline for env-force tests (#4095 flipped defaults to calm).
fn animated_settings() -> Settings {
    Settings {
        calm_mode: false,
        low_motion: false,
        load_error: None,
        fancy_animations: true,
        show_tool_details: true,
        transcript_spacing: "spacious".to_string(),
        ..Settings::default()
    }
}

#[test]
fn apply_preset_calm_sets_bundle_and_preserves_evidence() {
    let mut settings = Settings::default();
    // Density is calm by default; motion is an independent axis.
    assert!(settings.calm_mode);
    settings.show_thinking = false;

    let changed = settings.apply_preset("CALM").expect("calm preset applies");
    assert_eq!(
        changed,
        CALM_PRESET_FIELDS
            .iter()
            .map(|(k, _)| *k)
            .collect::<Vec<_>>()
    );

    assert!(settings.calm_mode);
    assert_eq!(settings.tool_collapse_mode, "calm");
    assert_eq!(settings.transcript_spacing, "compact");
    assert!(settings.low_motion);
    assert!(!settings.fancy_animations);
    assert!(!settings.show_tool_details);
    // Calm does not override the user's reasoning preference.
    assert!(!settings.show_thinking);
}

#[test]
fn default_settings_use_spacious_transcript_spacing() {
    let settings = Settings::default();
    assert!(settings.calm_mode);
    assert!(!settings.show_tool_details);
    assert!(!settings.low_motion);
    assert!(settings.fancy_animations);
    assert_eq!(settings.transcript_spacing, "spacious");
    assert_eq!(settings.tool_collapse_mode, "compact");
    assert!(settings.show_thinking);
    assert!(!settings.thinking_default_expanded);
}

#[test]
fn density_hints_match_selectable_values() {
    use codewhale_localization::{Locale, tr_key};

    for key in ["transcript_spacing", "composer_density"] {
        let setting = codewhale_config::setting(key).expect("density setting");
        let expected = setting.values().expect("density choices").join(" | ");
        let hint = setting.ui.expect("density setting row").description;
        for &locale in Locale::shipped() {
            assert_eq!(
                tr_key(locale, hint).as_ref(),
                expected.as_str(),
                "hint for {key} ({locale:?})"
            );
        }
    }
}

#[test]
fn retired_tip_counts_load_and_are_dropped_on_the_next_save() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.toml");
    std::fs::write(
        &path,
        concat!(
            "# my notes\n",
            "theme = \"terminal\"\n",
            "contextual_tips = false\n",
            "\n",
            "[behavioral_tip_impressions]\n",
            "cleared_input_restore = 2\n",
            "\n",
            "[footer_hint_uses]\n",
            "help_route = 1\n",
        ),
    )
    .unwrap();
    let mut settings =
        Settings::load_persisted_from_candidates(Some(path.clone()), None, None).unwrap();
    assert!(settings.load_error.is_none());
    assert_eq!(settings.theme, "terminal");
    assert!(!settings.contextual_tips);

    settings.set("contextual_tips", "on").unwrap();
    settings.save_to_path(&path).unwrap();

    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("behavioral_tip_impressions"), "{saved}");
    assert!(!saved.contains("cleared_input_restore"), "{saved}");
    assert!(saved.contains("# my notes"), "{saved}");
    let restored: Settings = toml::from_str(&saved).unwrap();
    assert_eq!(restored.theme, "terminal");
    assert!(restored.contextual_tips);
    assert_eq!(restored.footer_hint_uses.get("help_route"), Some(&1));
}

#[test]
fn contextual_tips_default_on_and_round_trip_opt_out() {
    let old: Settings = toml::from_str("").unwrap();
    assert!(old.contextual_tips);
    let mut settings = old;
    settings.set("contextual_tips", "off").unwrap();
    let restored: Settings = toml::from_str(&toml::to_string(&settings).unwrap()).unwrap();
    assert!(!restored.contextual_tips);
}

#[test]
fn settings_save_preserves_malformed_document_instead_of_fallback_defaults() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("settings.toml");
    let malformed = "theme = [private_fixture_payload\n";
    std::fs::write(&path, malformed).unwrap();
    let mut settings =
        Settings::load_persisted_from_candidates(Some(path.clone()), None, None).unwrap();
    assert!(settings.load_error.is_some());
    // Hint-use writers use this same save boundary as the opt-out.
    settings.footer_hint_uses.insert("help_route".into(), 1);
    let error = settings.save_to_path(&path).unwrap_err().to_string();
    assert_eq!(std::fs::read_to_string(path).unwrap(), malformed);
    assert!(!error.contains("private_fixture_payload"));
}

#[test]
fn plugin_dismissals_are_additive_and_omitted_until_used() {
    let old = toml::to_string_pretty(&Settings::default()).unwrap();
    assert!(!old.contains("dismissed_plugin_suggestions"));
    let mut settings: Settings = toml::from_str(&old).unwrap();
    assert!(settings.dismissed_plugin_suggestions.is_empty());
    settings
        .dismissed_plugin_suggestions
        .insert("supabase".into());
    let encoded = toml::to_string_pretty(&settings).unwrap();
    let decoded: Settings = toml::from_str(&encoded).unwrap();
    assert!(decoded.dismissed_plugin_suggestions.contains("supabase"));
}

#[test]
fn footer_hint_uses_are_backward_compatible_and_persist_when_recorded() {
    let default_body = toml::to_string_pretty(&Settings::default()).expect("serialize");
    assert!(!default_body.contains("footer_hint_uses"));

    let mut settings = Settings::default();
    settings
        .footer_hint_uses
        .insert("permission_cycle".to_string(), 2);
    let body = toml::to_string_pretty(&settings).expect("serialize");
    let restored: Settings = toml::from_str(&body).expect("restore settings");
    assert_eq!(
        restored.footer_hint_uses.get("permission_cycle").copied(),
        Some(2)
    );
}

#[test]
fn apply_preset_rejects_unknown_name() {
    let mut settings = Settings::default();
    let err = settings.apply_preset("turbo").expect_err("unknown preset");
    assert!(err.to_string().contains("Unknown preset"));
    assert!(preset_fields("calm").is_some());
    assert!(preset_fields("turbo").is_none());
}

#[test]
fn default_settings_keep_auto_compact_as_unset_fallback() {
    let settings = Settings::default();
    // The persisted fallback remains false so a missing settings file does
    // not look like an explicit user preference. Startup resolves the
    // runtime default from the active model window unless the file contains
    // `auto_compact`.
    assert!(!settings.auto_compact);
    assert_eq!(settings.auto_compact_threshold_percent, 80.0);
    assert!(!settings.auto_compact_explicit);
}

#[test]
fn auto_compact_remains_explicitly_configurable() {
    let mut settings = Settings::default();
    settings.set("auto_compact", "on").expect("enable");
    assert!(settings.auto_compact);
    assert!(settings.auto_compact_explicit);
    settings.set("auto_compact", "off").expect("disable");
    assert!(!settings.auto_compact);
}

#[test]
fn unrelated_save_does_not_materialize_implicit_auto_compact_defaults() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    let settings = Settings {
        calm_mode: false,
        ..Settings::default()
    };

    settings.save_to_path(&path).expect("save settings");

    let body = std::fs::read_to_string(&path).expect("read settings");
    let document = toml::from_str::<toml::Value>(&body).expect("parse settings");
    assert!(!auto_compact_explicitly_configured_in_document(&document));
    let reloaded =
        Settings::load_persisted_from_candidates(Some(path), None, None).expect("reload settings");
    assert!(!reloaded.auto_compact_explicit);
    assert!(!reloaded.auto_compact);
    assert!(!reloaded.calm_mode);
}

#[test]
fn explicit_auto_compact_off_survives_save_and_reload() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    let mut settings = Settings::default();
    settings.set("auto_compact", "off").expect("disable");

    settings.save_to_path(&path).expect("save settings");

    assert!(auto_compact_explicitly_configured_from_candidates((
        Some(path.clone()),
        None,
        None,
    )));
    let reloaded =
        Settings::load_persisted_from_candidates(Some(path), None, None).expect("reload settings");
    assert!(reloaded.auto_compact_explicit);
    assert!(!reloaded.auto_compact);
}

#[test]
fn auto_compact_threshold_is_validated() {
    let mut settings = Settings::default();
    settings
        .set("auto_compact_threshold", "65%")
        .expect("threshold");
    assert!(settings.auto_compact, "a threshold expresses enable intent");
    assert_eq!(settings.auto_compact_threshold_percent, 65.0);
    assert!(settings.auto_compact_explicit);
    assert!(settings.set("auto_compact_threshold", "9").is_err());
    assert!(settings.set("auto_compact_threshold", "101").is_err());
}

#[test]
fn threshold_only_persisted_config_enables_auto_compaction() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    std::fs::write(&path, "auto_compact_threshold_percent = 65\n").expect("settings");

    let loaded = Settings::load_persisted_from_candidates(Some(path.clone()), None, None)
        .expect("load threshold-only settings");

    assert!(loaded.auto_compact);
    assert!(loaded.auto_compact_explicit);
    assert_eq!(loaded.auto_compact_threshold_percent, 65.0);
    assert!(auto_compact_explicitly_configured_from_candidates((
        Some(path),
        None,
        None,
    )));
}

#[test]
fn explicit_auto_compact_off_overrides_a_persisted_threshold() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    std::fs::write(
        &path,
        "auto_compact = false\nauto_compact_threshold_percent = 65\n",
    )
    .expect("settings");

    let loaded = Settings::load_persisted_from_candidates(Some(path.clone()), None, None)
        .expect("load explicit opt-out");

    assert!(!loaded.auto_compact);
    assert!(loaded.auto_compact_explicit);
    assert!(auto_compact_explicitly_configured_from_candidates((
        Some(path),
        None,
        None,
    )));
}

#[test]
fn default_settings_show_footer_water_strip() {
    let settings = Settings::default();
    assert!(
        settings.fancy_animations,
        "underwater presentation is the default"
    );
    assert!(!settings.low_motion);
    assert_eq!(settings.transcript_spacing, "spacious");
}

#[test]
fn retired_launch_screen_setting_is_accepted_and_dropped_on_save() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");
    std::fs::write(&path, "launch_screen = false\n").expect("legacy settings");

    let settings = Settings::load_persisted_from_candidates(Some(path.clone()), None, None)
        .expect("legacy setting must remain readable");
    settings
        .save_to_path(&path)
        .expect("save normalized settings");

    let saved = std::fs::read_to_string(&path).expect("read normalized settings");
    assert!(
        !saved.contains("launch_screen"),
        "the retired setting must not be written back: {saved}"
    );
}

#[test]
fn atomic_settings_replace_syncs_parent_dir_best_effort_after_persist() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("settings.toml");

    let mut synced_dir = None;
    atomically_replace_settings_file_with_dir_sync(&path, b"first = true\n", |dir| {
        synced_dir = Some(dir.to_path_buf());
        assert_eq!(
            std::fs::read_to_string(&path).expect("persisted before dir sync"),
            "first = true\n"
        );
        Ok(())
    })
    .expect("initial save");
    assert_eq!(synced_dir.as_deref(), Some(tmp.path()));

    atomically_replace_settings_file_with_dir_sync(&path, b"second = true\n", |_| {
        anyhow::bail!("injected directory sync failure")
    })
    .expect("best-effort parent directory sync must not fail a landed write");
    assert_eq!(
        std::fs::read_to_string(&path).expect("updated settings"),
        "second = true\n"
    );
}

#[test]
fn legacy_sidebar_focus_migrates_to_rail_panel_and_placement() {
    let migrate = |focus: &str| {
        let mut settings = Settings {
            sidebar_focus: focus.to_string(),
            ..Settings::default()
        };
        migrate_sidebar_settings_to_rail(&mut settings);
        settings
    };

    assert_eq!(migrate("agents").rail_panel, "agents");
    assert_eq!(migrate("subagents").rail_panel, "agents");
    assert_eq!(migrate("context").rail_panel, "context");
    assert_eq!(migrate("session").rail_panel, "context");
    assert_eq!(migrate("tasks").rail_panel, "tasks");
    assert_eq!(migrate("activity").rail_panel, "tasks");
    assert_eq!(migrate("pinned").rail_panel, "pinned");
    assert_eq!(migrate("work").rail_panel, "pinned");
    // `auto` is the shipped default for `sidebar_focus`, so this arm is
    // the effective default for every upgrading user — it must land on
    // the panel that hides itself when there is nothing to show, not on
    // the always-on pinned strip.
    assert_eq!(migrate("auto").rail_panel, "tasks");
    // A hidden sidebar becomes rail placement off.
    let hidden = migrate("hidden");
    assert_eq!(hidden.work_surface_placement, "off");
    // #5141's pinned sessions panel carries forward as the first-class
    // sessions rail.
    assert!(migrate("sessions").sessions_rail);
    assert!(migrate("sessions_rail").sessions_rail);
    // An explicit `rail_panel = "tasks"` in the document wins over the
    // auto→pinned migration even though "tasks" is the default value.
    let mut explicit = Settings {
        sidebar_focus: "auto".to_string(),
        rail_panel: "tasks".to_string(),
        rail_panel_explicit: true,
        ..Settings::default()
    };
    migrate_sidebar_settings_to_rail(&mut explicit);
    assert_eq!(explicit.rail_panel, "tasks");
    // Placement panels keep their placement when the rail hides.
    let mut bottom = Settings {
        sidebar_focus: "hidden".to_string(),
        work_surface_placement: "bottom".to_string(),
        work_surface_placement_explicit: true,
        ..Settings::default()
    };
    migrate_sidebar_settings_to_rail(&mut bottom);
    // Bottom is a valid explicit placement now, so migration keeps it.
    assert_eq!(bottom.work_surface_placement, "bottom");
}

#[test]
fn legacy_sidebar_width_maps_to_side_columns_and_new_keys_win() {
    let mut settings = Settings {
        sidebar_width_percent: 40,
        ..Settings::default()
    };
    migrate_sidebar_settings_to_rail(&mut settings);
    assert_eq!(settings.work_surface_side_width, 48);

    // The default percent leaves the default side width alone.
    let mut settings = Settings::default();
    migrate_sidebar_settings_to_rail(&mut settings);
    assert_eq!(settings.work_surface_side_width, 30);

    // An explicit rail panel wins over the migrated sidebar focus.
    let mut settings = Settings {
        sidebar_focus: "context".to_string(),
        rail_panel: "agents".to_string(),
        ..Settings::default()
    };
    migrate_sidebar_settings_to_rail(&mut settings);
    assert_eq!(settings.rail_panel, "agents");
}

#[test]
fn reasoning_effort_setting_normalizes_and_clears() {
    let mut settings = Settings::default();
    // `xhigh` and `ultra` are their own rungs since the thinking ladder,
    // so normalizing collapses spellings *within* a tier instead of
    // folding the top three tiers into `max`.
    for (input, stored) in [
        ("xhigh", "xhigh"),
        ("ultracode", "ultra"),
        ("maximum", "max"),
        // Slice 4, D3: `minimal` is a real rung with its own spelling, so it
        // round-trips instead of being folded onto `low`.
        ("minimal", "minimal"),
        ("minimum", "low"),
        ("light", "low"),
    ] {
        settings
            .set("reasoning_effort", input)
            .unwrap_or_else(|error| panic!("normalize {input}: {error}"));
        assert_eq!(settings.reasoning_effort.as_deref(), Some(stored));
    }
    settings
        .set("reasoning_effort", "default")
        .expect("clear effort");
    assert!(settings.reasoning_effort.is_none());
}

#[test]
fn paste_burst_detection_is_configurable_independent_of_bracketed_paste() {
    let mut settings = Settings::default();
    assert!(settings.bracketed_paste);
    assert!(settings.paste_burst_detection);

    settings
        .set("paste_burst_detection", "off")
        .expect("disable paste burst fallback");
    assert!(settings.bracketed_paste);
    assert!(!settings.paste_burst_detection);

    settings
        .set("bracketed_paste", "off")
        .expect("disable bracketed paste");
    assert!(!settings.bracketed_paste);
    assert!(!settings.paste_burst_detection);
}

#[test]
fn mention_completion_caps_are_configurable() {
    let mut settings = Settings::default();
    assert_eq!(settings.mention_menu_limit, 128);
    assert_eq!(settings.mention_walk_depth, 10);
    assert_eq!(settings.mention_menu_behavior, "fuzzy");
    settings
        .set("mention_menu_limit", "256")
        .expect("set mention menu limit");
    settings
        .set("mention_walk_depth", "0")
        .expect("allow unlimited walk depth");
    settings
        .set("mention_menu_behavior", "browser")
        .expect("set mention menu behavior");

    assert_eq!(settings.mention_menu_limit, 256);
    assert_eq!(settings.mention_walk_depth, 0);
    assert_eq!(settings.mention_menu_behavior, "browser");

    let err = settings
        .set("mention_walk_depth", "deep")
        .expect_err("non-numeric depth should fail");
    assert!(err.to_string().contains("invalid mention_walk_depth"));

    let err = settings
        .set("mention_menu_behavior", "random")
        .expect_err("unknown mention behavior should fail");
    assert!(err.to_string().contains("invalid mention_menu_behavior"));
}

#[test]
fn locale_normalizes_supported_values_and_rejects_unknowns() {
    let mut settings = Settings::default();
    for (input, expected) in [
        ("ja_JP.UTF-8", "ja"),
        ("zh-CN", "zh-Hans"),
        ("zh-TW", "zh-Hant"),
        ("zh-Hant", "zh-Hant"),
        ("es-MX", "es-419"),
        ("vi_VN.UTF-8", "vi"),
        ("ko-KR", "ko"),
        ("ca-ES", "ca"),
        ("de_DE.UTF-8", "de"),
        ("fr-FR", "fr"),
        ("id-ID", "id"),
        ("hi_IN.UTF-8", "hi"),
        ("ru-RU", "ru"),
        ("uk_UA.UTF-8", "uk"),
    ] {
        settings
            .set("locale", input)
            .unwrap_or_else(|err| panic!("set locale {input}: {err}"));
        assert_eq!(settings.locale, expected);
    }

    settings.set("language", "pt-PT").expect("set pt fallback");
    assert_eq!(settings.locale, "pt-BR");

    let err = settings
        .set("locale", "ar")
        .expect_err("Arabic is planned, not shipped");
    assert!(err.to_string().contains("invalid locale"));
}

#[test]
fn theme_normalizes_supported_values_and_rejects_unknowns() {
    let mut settings = Settings::default();
    assert_eq!(settings.theme, "underwater");

    settings
        .set("theme", "charcoal")
        .expect("set charcoal alternative");
    assert_eq!(settings.theme, "shoreline");

    settings.set("theme", "grayscale").expect("set grayscale");
    assert_eq!(settings.theme, "grayscale");

    settings.set("ui_theme", "black-white").expect("set alias");
    assert_eq!(settings.theme, "grayscale");

    settings.set("theme", "whale").expect("set dark alias");
    assert_eq!(settings.theme, "dark");

    settings
        .set("theme", "tokyonight")
        .expect("set community theme alias");
    assert_eq!(settings.theme, "tokyo-night");

    settings
        .set("theme", "solarized")
        .expect("set solarized alias");
    assert_eq!(settings.theme, "solarized-light");

    settings
        .set("theme", "custom:Ocean_1")
        .expect("custom selector validation must not depend on the file system");
    assert_eq!(settings.theme, "custom:ocean_1");

    let err = settings
        .set("theme", "nord")
        .expect_err("unknown theme should fail");
    assert!(err.to_string().contains("invalid theme"));
}

#[test]
fn background_color_normalizes_hex_and_accepts_default() {
    let mut settings = Settings::default();
    settings
        .set("background_color", "#1A1b26")
        .expect("set custom background");
    assert_eq!(settings.background_color.as_deref(), Some("#1a1b26"));

    settings
        .set("background", "default")
        .expect("reset custom background");
    assert_eq!(settings.background_color, None);
}

#[test]
fn background_color_rejects_invalid_hex() {
    let mut settings = Settings::default();
    let err = settings
        .set("background_color", "#123")
        .expect_err("short hex should fail");
    assert!(err.to_string().contains("invalid background_color"));
}

#[test]
fn cost_currency_normalizes_yuan_aliases_and_rejects_unknowns() {
    let mut settings = Settings::default();
    assert_eq!(settings.cost_currency, "usd");

    settings.set("cost_currency", "yuan").expect("set yuan");
    assert_eq!(settings.cost_currency, "cny");

    settings.set("currency", "rmb").expect("set rmb");
    assert_eq!(settings.cost_currency, "cny");

    let err = settings
        .set("cost_currency", "eur")
        .expect_err("unsupported currency");
    assert!(err.to_string().contains("invalid cost currency"));
}

#[test]
fn context_panel_is_configurable() {
    let mut settings = Settings::default();
    assert!(!settings.context_panel);

    settings
        .set("context_panel", "on")
        .expect("enable context panel");
    assert!(settings.context_panel);

    settings
        .set("session_panel", "off")
        .expect("disable context panel via alias");
    assert!(!settings.context_panel);
}

#[test]
fn tool_collapse_mode_is_configurable() {
    let mut settings = Settings::default();
    assert_eq!(settings.tool_collapse_mode, "compact");

    settings
        .set("tool_collapse", "expanded")
        .expect("expanded mode");
    assert_eq!(settings.tool_collapse_mode, "expanded");

    settings.set("collapse", "calm-only").expect("calm alias");
    assert_eq!(settings.tool_collapse_mode, "calm");

    settings.set("collapse", "off").expect("off alias");
    assert_eq!(settings.tool_collapse_mode, "expanded");

    // Issue #3256 proposes `collapsed` as the default verbosity name;
    // accept it (and the bare verb) as an alias of the canonical `compact`.
    settings
        .set("tool_collapse", "collapsed")
        .expect("collapsed alias");
    assert_eq!(settings.tool_collapse_mode, "compact");
    settings.set("tool_collapse", "expanded").expect("reset");
    settings
        .set("tool_collapse", "collapse")
        .expect("collapse alias");
    assert_eq!(settings.tool_collapse_mode, "compact");

    let err = settings
        .set("tool_collapse", "mystery")
        .expect_err("invalid collapse mode");
    assert!(err.to_string().contains("invalid tool collapse mode"));
}

#[test]
fn tool_collapse_threshold_is_not_a_settings_key() {
    // #3256: rollup min-run size stays a fixed runtime constant (3), not a
    // user setting — reject any accidental /set surface for it.
    let mut settings = Settings::default();
    let err = settings
        .set("tool_collapse_threshold", "5")
        .expect_err("threshold must not be configurable");
    assert!(
        err.to_string().contains("Unknown setting")
            || err.to_string().contains("unknown setting")
            || err.to_string().contains("Failed to update"),
        "unexpected error: {err}"
    );
    assert_eq!(settings.tool_collapse_mode, "compact");
    assert!(!settings.show_tool_details);
}

#[test]
fn display_localizes_header_and_config_file_label() {
    let settings = Settings::default();
    let en = settings.display(codewhale_localization::Locale::En);
    assert!(en.contains("Settings:"), "english header missing:\n{en}");
    assert!(
        en.contains("Config file:"),
        "english config label missing:\n{en}"
    );

    let zh = settings.display(codewhale_localization::Locale::ZhHans);
    assert!(zh.contains("设置"), "chinese header missing:\n{zh}");
    assert!(
        zh.contains("配置文件"),
        "chinese config label missing:\n{zh}"
    );
}

#[test]
fn display_does_not_present_archived_route_preferences_as_current_defaults() {
    let settings = Settings {
        default_provider: Some("zai".to_string()),
        default_model: Some("deepseek-v4-pro".to_string()),
        provider_models: Some(std::collections::HashMap::from([
            ("zai".to_string(), "GLM-5.2".to_string()),
            ("deepseek".to_string(), "deepseek-v4-flash".to_string()),
        ])),
        ..Settings::default()
    };

    let display = settings.display(codewhale_localization::Locale::En);

    assert!(display.contains("model defaults:     config.toml (use /config)"));
    for archived in [
        "deepseek_fallback:",
        "default_provider:",
        "provider_models:",
        "default_model:",
        "GLM-5.2",
        "deepseek-v4-pro",
        "deepseek-v4-flash",
    ] {
        assert!(
            !display.contains(archived),
            "archived value shown as current: {display}"
        );
    }
}

#[test]
fn legacy_default_model_keeps_its_spelling_for_custom_deepseek_endpoints() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("settings.toml");
    for (value, expected) in [
        ("deepseek-ai/DeepSeek-V4-Pro", "deepseek-ai/DeepSeek-V4-Pro"),
        (" deepseek-reasoner ", "deepseek-reasoner"),
        ("AUTO", "auto"),
    ] {
        std::fs::write(&path, format!("default_model = '{value}'\n")).unwrap();
        let settings = Settings::load_persisted_from_candidates_with_migration(
            Some(path.clone()),
            None,
            None,
            false,
        )
        .unwrap();
        assert_eq!(settings.default_model.as_deref(), Some(expected));
    }

    std::fs::write(&path, "default_model = 'deepseek-ai/DeepSeek-V4-Pro'\n").unwrap();
    let settings =
        Settings::load_persisted_from_candidates_with_migration(Some(path), None, None, false)
            .unwrap();
    let mut config: crate::config::Config = toml::from_str(
        "provider = \"deepseek\"\n[providers.deepseek]\nbase_url = \"https://models.example/v1\"\n",
    )
    .unwrap();
    config.apply_saved_selection(&settings);
    let model = config.default_model();
    let wire = codewhale_config::route::resolve_model(
        codewhale_config::ProviderKind::Deepseek,
        &model,
        Some(&config.active_route_base_url()),
    )
    .expect("custom endpoint id resolves")
    .wire_id;
    assert_eq!(wire, "deepseek-ai/DeepSeek-V4-Pro");
}

#[test]
fn archived_model_preferences_survive_serialization_but_reject_new_settings_writes() {
    let mut settings: Settings = toml::from_str(
            "default_provider = 'zai'\ndefault_model = 'deepseek-v4-pro'\n[provider_models]\nzai = 'GLM-5.3'\n",
        ).expect("legacy preferences");
    let before = toml::to_string(&settings).expect("legacy snapshot");

    for key in ["model", "default_model"] {
        let error = settings
            .set(key, "deepseek-v4-flash")
            .expect_err("canonical config owns models");
        assert!(error.to_string().contains("/config model"));
    }

    assert_eq!(
        toml::to_string(&settings).expect("unchanged legacy snapshot"),
        before
    );
    let restored: Settings = toml::from_str(&before).expect("preserved migration inputs");
    assert_eq!(restored.default_provider.as_deref(), Some("zai"));
    assert_eq!(restored.default_model.as_deref(), Some("deepseek-v4-pro"));
    assert_eq!(
        restored
            .provider_models
            .as_ref()
            .and_then(|models| models.get("zai"))
            .map(String::as_str),
        Some("GLM-5.3")
    );
}

#[test]
fn legacy_enabled_models_table_still_loads_and_round_trips() {
    let settings: Settings = toml::from_str(
        r#"
[enabled_models]
zai = ["GLM-5.2", "GLM-5.3"]
"#,
    )
    .expect("legacy enabled_models loads");
    assert!(settings.provider_models.is_none());
    assert_eq!(
        settings
            .enabled_models
            .as_ref()
            .and_then(|models| models.get("zai")),
        Some(&vec!["GLM-5.2".to_string(), "GLM-5.3".to_string()])
    );
    let encoded = toml::to_string(&settings).expect("serialize enabled models");
    let decoded: Settings = toml::from_str(&encoded).expect("deserialize enabled models");
    assert_eq!(decoded.enabled_models, settings.enabled_models);
}

/// Tests that mutate process-global `NO_ANIMATIONS` serialise
/// through this guard so the cargo parallel runner doesn't
/// observe interleaved overrides. Uses the process-wide test env
/// lock so this serializes with the TERM_PROGRAM tests too —
/// otherwise a `NO_ANIMATIONS=1` leak from this test family can
/// flip a concurrent `TERM_PROGRAM=iTerm` test's `low_motion`
/// assertion through the shared `apply_env_overrides` path.
fn no_animations_test_guard() -> crate::test_support::TestEnvLock {
    crate::test_support::lock_test_env()
}

#[test]
fn no_animations_env_forces_low_motion_on() {
    let _g = no_animations_test_guard();
    // SAFETY: tests in this group serialise through the guard.
    unsafe {
        std::env::set_var("NO_ANIMATIONS", "1");
    }
    let mut settings = animated_settings();
    assert!(!settings.low_motion, "default is animated");
    assert!(settings.fancy_animations, "default shows the water strip");
    settings.apply_env_overrides();
    assert!(settings.low_motion, "NO_ANIMATIONS=1 forces low_motion");
    assert!(
        !settings.fancy_animations,
        "NO_ANIMATIONS=1 keeps fancy off"
    );
    // SAFETY: cleanup under the guard.
    unsafe {
        std::env::remove_var("NO_ANIMATIONS");
    }
}

#[test]
fn no_animations_env_overrides_user_opt_in() {
    let _g = no_animations_test_guard();
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("NO_ANIMATIONS", "true");
    }
    // User had explicitly opted into fancy animations on disk.
    let mut settings = Settings {
        fancy_animations: true,
        ..Settings::default()
    };
    settings.apply_env_overrides();
    assert!(
        !settings.fancy_animations,
        "platform NO_ANIMATIONS overrides user-opt-in fancy_animations"
    );
    assert!(settings.low_motion);
    // SAFETY: cleanup under the guard.
    unsafe {
        std::env::remove_var("NO_ANIMATIONS");
    }
}

#[test]
fn no_animations_env_recognises_truthy_spellings_only() {
    let _g = no_animations_test_guard();
    let prev_wt_session = std::env::var_os("WT_SESSION");
    let prev_tmux = std::env::var_os("TMUX");
    let prev_sty = std::env::var_os("STY");
    let prev_term_program = std::env::var_os("TERM_PROGRAM");
    let prev_term = std::env::var_os("TERM");
    let prev_ssh_client = std::env::var_os("SSH_CLIENT");
    let prev_ssh_tty = std::env::var_os("SSH_TTY");
    let prev_tilix_id = std::env::var_os("TILIX_ID");
    let prev_terminator_uuid = std::env::var_os("TERMINATOR_UUID");

    // The test is about NO_ANIMATIONS only. On Windows CI, an unmarked
    // console host now independently enables low_motion, so mark the host
    // as non-legacy while checking falsy spellings.
    // Clear multiplexer markers for the same reason: they also force
    // low_motion independently of NO_ANIMATIONS.
    // Clear TERM_PROGRAM, SSH, and other terminal-specific variables as they
    // also force low_motion independently of NO_ANIMATIONS.
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::remove_var("TMUX");
        std::env::remove_var("STY");
        std::env::remove_var("TERM_PROGRAM");
        std::env::remove_var("TERM");
        std::env::remove_var("SSH_CLIENT");
        std::env::remove_var("SSH_TTY");
        std::env::remove_var("TILIX_ID");
        std::env::remove_var("TERMINATOR_UUID");
    }
    #[cfg(windows)]
    unsafe {
        std::env::set_var("WT_SESSION", "test");
    }
    for truthy in ["1", "true", "True", "YES", "on"] {
        // SAFETY: serialised by the guard.
        unsafe {
            std::env::set_var("NO_ANIMATIONS", truthy);
        }
        let mut s = animated_settings();
        s.apply_env_overrides();
        assert!(s.low_motion, "{truthy:?} should be truthy");
    }
    for falsy in ["0", "false", "no", "off", ""] {
        // SAFETY: serialised by the guard.
        unsafe {
            std::env::set_var("NO_ANIMATIONS", falsy);
        }
        let mut s = animated_settings();
        s.apply_env_overrides();
        assert!(!s.low_motion, "{falsy:?} should be falsy");
    }
    // SAFETY: cleanup under the guard.
    unsafe {
        std::env::remove_var("NO_ANIMATIONS");
        match prev_wt_session {
            Some(v) => std::env::set_var("WT_SESSION", v),
            None => std::env::remove_var("WT_SESSION"),
        }
        match prev_tmux {
            Some(v) => std::env::set_var("TMUX", v),
            None => std::env::remove_var("TMUX"),
        }
        match prev_sty {
            Some(v) => std::env::set_var("STY", v),
            None => std::env::remove_var("STY"),
        }
        match prev_term_program {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_term {
            Some(v) => std::env::set_var("TERM", v),
            None => std::env::remove_var("TERM"),
        }
        match prev_ssh_client {
            Some(v) => std::env::set_var("SSH_CLIENT", v),
            None => std::env::remove_var("SSH_CLIENT"),
        }
        match prev_ssh_tty {
            Some(v) => std::env::set_var("SSH_TTY", v),
            None => std::env::remove_var("SSH_TTY"),
        }
        match prev_tilix_id {
            Some(v) => std::env::set_var("TILIX_ID", v),
            None => std::env::remove_var("TILIX_ID"),
        }
        match prev_terminator_uuid {
            Some(v) => std::env::set_var("TERMINATOR_UUID", v),
            None => std::env::remove_var("TERMINATOR_UUID"),
        }
    }
}

/// Serialise tests that mutate `TERM_PROGRAM` through this guard.
/// Uses the process-wide test env lock so this serializes not just
/// with itself but with every other env-mutating test in the suite
/// — otherwise a concurrent test that calls `animated_settings()`
/// can read whatever value our two `set_var`s have raced into the
/// env at that instant.
fn term_program_test_guard() -> crate::test_support::TestEnvLock {
    crate::test_support::lock_test_env()
}

#[test]
fn vscode_uses_calm_rendering_without_changing_text_cadence() {
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "vscode");
    }
    let mut settings = animated_settings();
    assert!(!settings.low_motion, "default is animated");
    settings.apply_env_overrides();
    assert!(
        settings.low_motion,
        "TERM_PROGRAM=vscode must disable decorative motion"
    );
    assert!(!settings.fancy_animations);
    assert!(
        settings.constrained_frame_rate,
        "TERM_PROGRAM=vscode should cap redraws without changing animation semantics"
    );
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn ghostty_term_program_keeps_full_motion_without_the_legacy_30_fps_cap() {
    let _g = term_program_test_guard();
    let _tmux = crate::test_support::EnvVarGuard::remove("TMUX");
    let _sty = crate::test_support::EnvVarGuard::remove("STY");
    let _tilix_id = crate::test_support::EnvVarGuard::remove("TILIX_ID");
    let _terminator_uuid = crate::test_support::EnvVarGuard::remove("TERMINATOR_UUID");
    let _no_animations = crate::test_support::EnvVarGuard::remove("NO_ANIMATIONS");
    // Neutralize the SSH markers: production intentionally caps motion
    // over SSH, and the suite routinely runs inside one.
    let _ssh_client = crate::test_support::EnvVarGuard::remove("SSH_CLIENT");
    let _ssh_connection = crate::test_support::EnvVarGuard::remove("SSH_CONNECTION");
    let _ssh_tty = crate::test_support::EnvVarGuard::remove("SSH_TTY");
    let prev = std::env::var_os("TERM_PROGRAM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "Ghostty");
    }
    let mut settings = animated_settings();
    assert!(!settings.low_motion, "default is animated");
    settings.apply_env_overrides();
    assert!(!settings.low_motion);
    assert!(settings.fancy_animations);
    assert!(!settings.constrained_frame_rate);
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn ghostty_term_fallback_keeps_full_motion_without_the_legacy_30_fps_cap() {
    let _g = term_program_test_guard();
    let _tmux = crate::test_support::EnvVarGuard::remove("TMUX");
    let _sty = crate::test_support::EnvVarGuard::remove("STY");
    let _tilix_id = crate::test_support::EnvVarGuard::remove("TILIX_ID");
    let _terminator_uuid = crate::test_support::EnvVarGuard::remove("TERMINATOR_UUID");
    let _no_animations = crate::test_support::EnvVarGuard::remove("NO_ANIMATIONS");
    // Neutralize the SSH markers: production intentionally caps motion
    // over SSH, and the suite routinely runs inside one.
    let _ssh_client = crate::test_support::EnvVarGuard::remove("SSH_CLIENT");
    let _ssh_connection = crate::test_support::EnvVarGuard::remove("SSH_CONNECTION");
    let _ssh_tty = crate::test_support::EnvVarGuard::remove("SSH_TTY");
    let prev_program = std::env::var_os("TERM_PROGRAM");
    let prev_term = std::env::var_os("TERM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::remove_var("TERM_PROGRAM");
        std::env::set_var("TERM", "xterm-ghostty");
    }
    let mut settings = Settings::default();
    settings.apply_env_overrides();
    assert!(!settings.low_motion);
    assert!(settings.fancy_animations);
    assert!(!settings.constrained_frame_rate);
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev_program {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_term {
            Some(v) => std::env::set_var("TERM", v),
            None => std::env::remove_var("TERM"),
        }
    }
}

#[test]
fn non_vscode_term_program_does_not_force_low_motion() {
    let _g = term_program_test_guard();
    let _no_animations = crate::test_support::EnvVarGuard::remove("NO_ANIMATIONS");
    let prev = std::env::var_os("TERM_PROGRAM");
    let prev_term = std::env::var_os("TERM");
    let prev_ssh_client = std::env::var_os("SSH_CLIENT");
    let prev_ssh_tty = std::env::var_os("SSH_TTY");
    let prev_tilix_id = std::env::var_os("TILIX_ID");
    let prev_terminator_uuid = std::env::var_os("TERMINATOR_UUID");
    let prev_tmux = std::env::var_os("TMUX");
    let prev_sty = std::env::var_os("STY");
    // SAFETY: serialised by the guard. Clear SSH_* so a real
    // SSH session running the test suite doesn't make this
    // assertion trivially fail — the SSH path is exercised
    // separately by `ssh_session_forces_low_motion_on`.
    unsafe {
        std::env::remove_var("SSH_CLIENT");
        std::env::remove_var("SSH_TTY");
        std::env::remove_var("TERM");
        std::env::remove_var("TILIX_ID");
        std::env::remove_var("TERMINATOR_UUID");
        std::env::remove_var("TMUX");
        std::env::remove_var("STY");
    }
    for program in ["iTerm.app", "Apple_Terminal", "WezTerm", "xterm-256color"] {
        // SAFETY: serialised by the guard.
        unsafe {
            std::env::set_var("TERM_PROGRAM", program);
        }
        let mut s = animated_settings();
        s.apply_env_overrides();
        assert!(
            !s.low_motion,
            "TERM_PROGRAM={program:?} should not force low_motion"
        );
    }
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_term {
            Some(v) => std::env::set_var("TERM", v),
            None => std::env::remove_var("TERM"),
        }
        if let Some(v) = prev_ssh_client {
            std::env::set_var("SSH_CLIENT", v);
        }
        if let Some(v) = prev_ssh_tty {
            std::env::set_var("SSH_TTY", v);
        }
        if let Some(v) = prev_tilix_id {
            std::env::set_var("TILIX_ID", v);
        }
        if let Some(v) = prev_terminator_uuid {
            std::env::set_var("TERMINATOR_UUID", v);
        }
        if let Some(v) = prev_tmux {
            std::env::set_var("TMUX", v);
        }
        if let Some(v) = prev_sty {
            std::env::set_var("STY", v);
        }
    }
}

#[test]
fn tilix_and_terminator_cap_redraws_without_disabling_motion() {
    let _g = term_program_test_guard();
    let _no_animations = crate::test_support::EnvVarGuard::remove("NO_ANIMATIONS");
    // Neutralize the SSH markers: production intentionally caps motion
    // over SSH, and the suite routinely runs inside one.
    let _ssh_client = crate::test_support::EnvVarGuard::remove("SSH_CLIENT");
    let _ssh_connection = crate::test_support::EnvVarGuard::remove("SSH_CONNECTION");
    let _ssh_tty = crate::test_support::EnvVarGuard::remove("SSH_TTY");
    let prev_term_program = std::env::var_os("TERM_PROGRAM");
    let prev_tilix_id = std::env::var_os("TILIX_ID");
    let prev_terminator_uuid = std::env::var_os("TERMINATOR_UUID");
    let prev_wt_session = std::env::var_os("WT_SESSION");

    for (var, val) in [
        ("TILIX_ID", "d5b5b5d6-tilix-session"),
        ("TERMINATOR_UUID", "urn:uuid:terminator-session"),
    ] {
        // SAFETY: serialised by the guard.
        unsafe {
            std::env::remove_var("TERM_PROGRAM");
            std::env::remove_var("TILIX_ID");
            std::env::remove_var("TERMINATOR_UUID");
            std::env::set_var(var, val);
            // A native Windows test process without any modern-terminal
            // marker is intentionally treated as legacy ConHost. This
            // test isolates the VTE signal instead, so keep that separate
            // platform heuristic from changing its motion assertions.
            #[cfg(windows)]
            std::env::set_var("WT_SESSION", "codewhale-test");
        }
        let mut settings = animated_settings();
        assert!(!settings.low_motion, "default is animated");
        settings.apply_env_overrides();
        assert!(
            settings.constrained_frame_rate,
            "{var} must cap redraws to prevent VTE flicker (#1470)"
        );
        assert!(
            !settings.low_motion,
            "{var} must not change motion semantics"
        );
        assert!(
            settings.fancy_animations,
            "{var} must not disable the ocean treatment"
        );
    }

    // SAFETY: cleanup under the guard.
    unsafe {
        match prev_term_program {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_tilix_id {
            Some(v) => std::env::set_var("TILIX_ID", v),
            None => std::env::remove_var("TILIX_ID"),
        }
        match prev_terminator_uuid {
            Some(v) => std::env::set_var("TERMINATOR_UUID", v),
            None => std::env::remove_var("TERMINATOR_UUID"),
        }
        match prev_wt_session {
            Some(v) => std::env::set_var("WT_SESSION", v),
            None => std::env::remove_var("WT_SESSION"),
        }
    }
}

#[test]
fn termius_term_program_forces_low_motion_on() {
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "Termius");
    }
    let mut settings = animated_settings();
    assert!(!settings.low_motion, "default is animated");
    settings.apply_env_overrides();
    assert!(
        settings.low_motion,
        "TERM_PROGRAM=Termius must enable low_motion to prevent flickering (#1433)"
    );
    assert!(
        !settings.fancy_animations,
        "TERM_PROGRAM=Termius must disable fancy_animations"
    );
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn legacy_windows_console_host_detects_unmarked_shell() {
    assert!(legacy_windows_console_host_env([
        None, None, None, None, None, None, None, None
    ]));
}

#[test]
fn legacy_windows_console_host_excludes_modern_terminal_markers() {
    use std::ffi::OsStr;

    let marker = Some(OsStr::new("1"));
    assert!(!legacy_windows_console_host_env([
        marker, None, None, None, None, None, None, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, marker, None, None, None, None, None, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, None, marker, None, None, None, None, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, None, None, marker, None, None, None, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, None, None, None, marker, None, None, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, None, None, None, None, marker, None, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, None, None, None, None, None, marker, None
    ]));
    assert!(!legacy_windows_console_host_env([
        None, None, None, None, None, None, None, marker
    ]));
}

#[cfg(windows)]
#[test]
fn unmarked_windows_console_forces_calm_rendering() {
    let _g = term_program_test_guard();
    let vars = [
        "WT_SESSION",
        "ConEmuPID",
        "TERM_PROGRAM",
        "WEZTERM_EXECUTABLE",
        "WEZTERM_PANE",
        "ALACRITTY_WINDOW_ID",
        "ANSICON",
        "TERM",
        "SSH_CLIENT",
        "SSH_TTY",
        "NO_ANIMATIONS",
        "PTYXIS_VERSION",
    ];
    let prev: Vec<_> = vars
        .iter()
        .map(|name| (*name, std::env::var_os(name)))
        .collect();

    // SAFETY: serialised by the guard.
    unsafe {
        for name in vars {
            std::env::remove_var(name);
        }
    }

    let mut settings = animated_settings();
    assert!(!settings.low_motion, "default is animated");
    assert!(settings.fancy_animations, "default shows the water strip");
    assert_eq!(settings.synchronized_output, "auto");
    settings.apply_env_overrides();
    assert!(settings.low_motion);
    assert!(!settings.fancy_animations);
    assert!(
        settings.bracketed_paste,
        "env-only conhost fallback must not persistently mutate bracketed_paste (#1102)"
    );
    assert!(
        !settings.effective_bracketed_paste(),
        "legacy Windows console hosts do not support crossterm bracketed paste (#1102)"
    );
    assert_eq!(settings.synchronized_output, "off");

    // SAFETY: cleanup under the guard.
    unsafe {
        for (name, value) in prev {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

#[test]
fn ssh_session_forces_low_motion_on() {
    let _g = term_program_test_guard();
    let prev_client = std::env::var_os("SSH_CLIENT");
    let prev_tty = std::env::var_os("SSH_TTY");
    let prev_term_program = std::env::var_os("TERM_PROGRAM");
    for (var, val) in [
        ("SSH_CLIENT", "192.168.1.100 50000 22"),
        ("SSH_TTY", "/dev/pts/0"),
    ] {
        // SAFETY: serialised by the guard.
        unsafe {
            std::env::remove_var("SSH_CLIENT");
            std::env::remove_var("SSH_TTY");
            // Clear TERM_PROGRAM so the test isolates the SSH signal
            // — otherwise a leaked `TERM_PROGRAM=vscode` from a
            // concurrent test would already have forced low_motion
            // and the SSH-only assertion below would be a tautology.
            std::env::remove_var("TERM_PROGRAM");
            std::env::set_var(var, val);
        }
        let mut s = Settings::default();
        s.apply_env_overrides();
        assert!(
            s.low_motion,
            "{var}={val:?} must enable low_motion to prevent flickering in SSH sessions (#1433)"
        );
        assert!(
            !s.fancy_animations,
            "{var}={val:?} must disable fancy_animations in SSH sessions (#1433)"
        );
    }
    // SAFETY: cleanup under the guard.
    unsafe {
        std::env::remove_var("SSH_CLIENT");
        std::env::remove_var("SSH_TTY");
        if let Some(v) = prev_client {
            std::env::set_var("SSH_CLIENT", v);
        }
        if let Some(v) = prev_tty {
            std::env::set_var("SSH_TTY", v);
        }
        match prev_term_program {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn terminal_multiplexer_caps_redraws_without_disabling_motion() {
    let _g = term_program_test_guard();
    let vars = [
        "TMUX",
        "STY",
        "TERM_PROGRAM",
        "SSH_CLIENT",
        "SSH_TTY",
        "TILIX_ID",
        "TERMINATOR_UUID",
        "NO_ANIMATIONS",
        "WT_SESSION",
    ];
    let prev: Vec<_> = vars
        .iter()
        .map(|name| (*name, std::env::var_os(name)))
        .collect();

    for (var, val) in [
        ("TMUX", "/tmp/tmux-501/default,1234,0"),
        ("STY", "1234.pts-0.host"),
    ] {
        // SAFETY: serialised by the guard.
        unsafe {
            for name in vars {
                std::env::remove_var(name);
            }
            std::env::set_var(var, val);
            #[cfg(windows)]
            std::env::set_var("WT_SESSION", "codewhale-test");
        }
        let mut settings = animated_settings();
        assert!(!settings.low_motion, "default is animated");
        assert!(settings.fancy_animations, "default shows the water strip");
        settings.apply_env_overrides();
        assert!(!settings.low_motion, "{var} must preserve authored motion");
        assert!(
            settings.fancy_animations,
            "{var} must preserve Ocean motion"
        );
        assert!(
            settings.constrained_frame_rate,
            "{var}={val:?} must cap redraws under terminal multiplexers"
        );
    }

    // SAFETY: cleanup under the guard.
    unsafe {
        for (name, value) in prev {
            match value {
                Some(value) => std::env::set_var(name, value),
                None => std::env::remove_var(name),
            }
        }
    }
}

// ────────────────────────────────────────────────────────────────────────
// synchronized_output / Ptyxis flicker detection
// ────────────────────────────────────────────────────────────────────────

#[test]
fn synchronized_output_defaults_to_auto_and_resolves_to_enabled() {
    let s = Settings::default();
    assert_eq!(s.synchronized_output, "auto");
    assert!(
        s.synchronized_output_enabled(),
        "auto must keep DEC 2026 on so terminals that support it stay tear-free"
    );
}

#[test]
fn synchronized_output_off_disables_dec_2026() {
    let s = Settings {
        synchronized_output: "off".to_string(),
        ..Settings::default()
    };
    assert!(!s.synchronized_output_enabled());
}

#[test]
fn synchronized_output_on_keeps_dec_2026_enabled() {
    let s = Settings {
        synchronized_output: "on".to_string(),
        ..Settings::default()
    };
    assert!(s.synchronized_output_enabled());
}

#[test]
fn synchronized_output_set_command_accepts_aliases() {
    let mut s = Settings::default();
    for value in ["auto", "AUTO", "default"] {
        s.set("synchronized_output", value).expect("valid");
        assert_eq!(s.synchronized_output, "auto");
    }
    for value in ["on", "true", "yes", "1", "ENABLED"] {
        s.set("sync_output", value).expect("valid");
        assert_eq!(s.synchronized_output, "on");
    }
    for value in ["off", "false", "no", "0", "DISABLED"] {
        s.set("sync", value).expect("valid");
        assert_eq!(s.synchronized_output, "off");
    }
    let err = s
        .set("synchronized_output", "maybe")
        .expect_err("unknown value rejected");
    assert!(
        err.to_string().contains("synchronized_output"),
        "error names the offending key: {err}"
    );
}

#[test]
fn composer_multiline_mode_defaults_off_and_accepts_boolean_aliases() {
    let mut settings = Settings::default();
    assert!(!settings.composer_multiline_mode);

    settings.set("multiline", "on").expect("enable multiline");
    assert!(settings.composer_multiline_mode);

    settings
        .set("composer_multiline_mode", "false")
        .expect("disable multiline");
    assert!(!settings.composer_multiline_mode);
}

#[test]
fn ptyxis_term_program_flips_synchronized_output_off() {
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    let prev_ptyxis = std::env::var_os("PTYXIS_VERSION");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "Ptyxis");
        std::env::remove_var("PTYXIS_VERSION");
    }
    let mut s = Settings::default();
    assert_eq!(s.synchronized_output, "auto");
    s.apply_env_overrides();
    assert_eq!(
        s.synchronized_output, "off",
        "Ptyxis 50.x mishandles DEC 2026 — auto must flip to off so VTE 0.84 stops flickering"
    );
    assert!(
        !s.synchronized_output_enabled(),
        "resolved boolean must agree with stored string"
    );
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_ptyxis {
            Some(v) => std::env::set_var("PTYXIS_VERSION", v),
            None => std::env::remove_var("PTYXIS_VERSION"),
        }
    }
}

#[test]
fn tabby_uses_calm_rendering_for_stable_ime_cursor() {
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "Tabby");
    }
    let mut settings = animated_settings();
    settings.apply_env_overrides();
    assert!(settings.low_motion);
    assert!(!settings.fancy_animations);
    assert!(settings.constrained_frame_rate);
    assert_eq!(settings.synchronized_output, "off");
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn ptyxis_version_env_alone_flips_synchronized_output_off() {
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    let prev_ptyxis = std::env::var_os("PTYXIS_VERSION");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::remove_var("TERM_PROGRAM");
        std::env::set_var("PTYXIS_VERSION", "50.1");
    }
    let mut s = Settings::default();
    s.apply_env_overrides();
    assert_eq!(
        s.synchronized_output, "off",
        "PTYXIS_VERSION alone is sufficient — Ptyxis sets this even when TERM_PROGRAM isn't propagated"
    );
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_ptyxis {
            Some(v) => std::env::set_var("PTYXIS_VERSION", v),
            None => std::env::remove_var("PTYXIS_VERSION"),
        }
    }
}

#[test]
fn ptyxis_does_not_override_user_explicit_on() {
    // Users who set `synchronized_output = "on"` (e.g. to confirm a
    // Ptyxis upgrade fixed it) must keep DEC 2026 even on Ptyxis.
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "ptyxis");
    }
    let mut s = Settings {
        synchronized_output: "on".to_string(),
        ..Settings::default()
    };
    s.apply_env_overrides();
    assert_eq!(
        s.synchronized_output, "on",
        "explicit user override must beat the Ptyxis env heuristic"
    );
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn ptyxis_does_not_override_user_explicit_off() {
    // A user with `synchronized_output = "off"` on a non-Ptyxis
    // terminal stays off after env detection (no-op flip).
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    // SAFETY: serialised by the guard.
    unsafe {
        std::env::set_var("TERM_PROGRAM", "xterm-256color");
    }
    let mut s = Settings {
        synchronized_output: "off".to_string(),
        ..Settings::default()
    };
    s.apply_env_overrides();
    assert_eq!(s.synchronized_output, "off");
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
    }
}

#[test]
fn non_ptyxis_term_programs_keep_synchronized_output_auto() {
    let _g = term_program_test_guard();
    let prev = std::env::var_os("TERM_PROGRAM");
    let prev_ptyxis = std::env::var_os("PTYXIS_VERSION");
    // SAFETY: clean slate so non-Ptyxis programs don't see a leaked
    // PTYXIS_VERSION from another test.
    unsafe {
        std::env::remove_var("PTYXIS_VERSION");
    }
    for program in [
        "iTerm.app",
        "Apple_Terminal",
        "WezTerm",
        "xterm-256color",
        "gnome-terminal-server",
        // The Ghostty / VS Code paths keep DEC 2026 enabled; both handle
        // synchronized output cleanly even though their motion policies
        // differ.
        "ghostty",
        "vscode",
    ] {
        // SAFETY: serialised by the guard.
        unsafe {
            std::env::set_var("TERM_PROGRAM", program);
        }
        let mut s = Settings::default();
        s.apply_env_overrides();
        assert_eq!(
            s.synchronized_output, "auto",
            "TERM_PROGRAM={program:?} must not opt out of DEC 2026"
        );
        assert!(
            s.synchronized_output_enabled(),
            "resolved boolean for {program:?} must stay enabled"
        );
    }
    // SAFETY: cleanup under the guard.
    unsafe {
        match prev {
            Some(v) => std::env::set_var("TERM_PROGRAM", v),
            None => std::env::remove_var("TERM_PROGRAM"),
        }
        match prev_ptyxis {
            Some(v) => std::env::set_var("PTYXIS_VERSION", v),
            None => std::env::remove_var("PTYXIS_VERSION"),
        }
    }
}

// ────────────────────────────────────────────────────────────────────────
// Settings store tests
// ────────────────────────────────────────────────────────────────────────

/// Serialise tests that mutate `DEEPSEEK_CONFIG_PATH` through this guard
/// so the parallel test runner doesn't observe interleaved env values.
fn config_path_test_guard() -> crate::test_support::TestEnvLock {
    crate::test_support::lock_test_env()
}

#[test]
fn startup_mode_writes_accept_act_plan_operate() {
    let mut settings = Settings::default();

    settings.set("default_mode", "plan").expect("plan mode");
    assert_eq!(settings.default_mode, "plan");
    settings
        .set("default_mode", "normal")
        .expect("legacy normal alias remains harmless");
    assert_eq!(settings.default_mode, "agent");
    settings
        .set("default_mode", "operate")
        .expect("operate stays an accepted alias");
    assert_eq!(settings.default_mode, "agent");
    settings
        .set("default_mode", "act")
        .expect("act alias maps to agent wire value");
    assert_eq!(settings.default_mode, "agent");

    let err = settings
        .set("default_mode", "yolo")
        .expect_err("yolo remains a permission migration alias, not a mode write");
    assert!(err.to_string().contains("work (agent) or plan"), "{err}");
}

#[test]
fn legacy_startup_modes_migrate_without_losing_permission_intent() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let codewhale_home = tmp.path().join(".codewhale");
    std::fs::create_dir_all(&codewhale_home).expect("codewhale home");
    std::fs::write(
        codewhale_home.join("settings.toml"),
        "default_mode = \"yolo\"\n",
    )
    .expect("legacy settings");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home = EnvVarRestore::set("CODEWHALE_HOME", &codewhale_home);
    let _home = EnvVarRestore::set("HOME", tmp.path());

    let loaded = Settings::load_persisted().expect("load legacy settings");

    assert_eq!(loaded.default_mode, "agent");
    assert_eq!(loaded.permission_posture.as_deref(), Some("full-access"));

    std::fs::write(
        codewhale_home.join("settings.toml"),
        "default_mode = \"operate\"\n",
    )
    .expect("operate startup settings");
    let loaded = Settings::load_persisted().expect("load operate settings");
    assert_eq!(loaded.default_mode, "agent");
    assert!(loaded.legacy_operate_default_detected());
    assert_eq!(loaded.permission_posture, None);
}

#[test]
fn unrelated_settings_save_preserves_inherited_default_mode() -> Result<()> {
    let _lock = config_path_test_guard();
    let root = tempfile::tempdir()?;
    let _home = EnvVarRestore::set("CODEWHALE_HOME", root.path());
    let _config = EnvVarRestore::set("CODEWHALE_CONFIG_PATH", root.path().join("config.toml"));
    let path = root.path().join("settings.toml");
    std::fs::write(&path, "default_mode = 'plan'\ncalm_mode = false\n")?;

    Settings::remove_observed_default_mode("plan")?;
    Settings::transact(|settings| settings.set("show_tool_details", "true"))?;
    let settings = Settings::load_persisted_read_only()?;
    assert_eq!(settings.default_mode, "agent");
    assert!(!settings.is_set("default_mode"));
    assert!(!settings.calm_mode);
    assert!(settings.show_tool_details);
    assert!(!std::fs::read_to_string(&path)?.contains("default_mode"));

    Settings::transact(|settings| settings.set("default_mode", "agent"))?;
    Settings::transact(|settings| settings.set("show_tool_details", "false"))?;
    let settings = Settings::load_persisted_read_only()?;
    assert_eq!(settings.default_mode, "agent");
    assert!(settings.is_set("default_mode"));
    assert!(!settings.show_tool_details);

    std::fs::write(&path, "default_mode = 'agent'\n")?;
    std::fs::write(root.path().join("tui.toml"), "theme = 'light'\n")?;
    assert!(Settings::load_persisted()?.tui_prefs_migration().is_some());
    let settings = Settings::load_persisted_read_only()?;
    assert_eq!(settings.theme, "light");
    assert_eq!(settings.default_mode, "agent");
    assert!(settings.is_set("default_mode"));

    std::fs::write(&path, "default_mode = 'yolo'\n")?;
    Settings::transact(|settings| settings.set("show_tool_details", "true"))?;
    let settings = Settings::load_persisted_read_only()?;
    assert_eq!(settings.default_mode, "agent");
    assert_eq!(settings.permission_posture.as_deref(), Some("full-access"));
    assert!(settings.is_set("default_mode"));
    assert!(settings.is_set("permission_posture"));
    Ok(())
}

#[test]
fn a_single_setting_edit_also_drops_retired_tip_counts() {
    let _lock = config_path_test_guard();
    let tmp = tempfile::tempdir().unwrap();
    let _home = EnvVarRestore::set("CODEWHALE_HOME", tmp.path());
    let _config = EnvVarRestore::set("CODEWHALE_CONFIG_PATH", tmp.path().join("demo.toml"));
    let path = tmp.path().join("demo.toml.settings.toml");
    std::fs::write(
        &path,
        "# mine\nfuture_field = 'keep'\n\n[behavioral_tip_impressions]\nplanning_mode = 1\n",
    )
    .unwrap();
    Settings::edit_persisted_key("contextual_tips", Some("off")).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("behavioral_tip_impressions"), "{saved}");
    assert!(!saved.contains("planning_mode"), "{saved}");
    assert!(saved.contains("# mine\nfuture_field = 'keep'"), "{saved}");
    assert!(!Settings::load_persisted().unwrap().contextual_tips);
}

#[test]
fn named_config_edits_only_its_companion_and_unsets_persisted_aliases() {
    let _lock = config_path_test_guard();
    let tmp = tempfile::tempdir().unwrap();
    let _home = EnvVarRestore::set("CODEWHALE_HOME", tmp.path());
    let _config = EnvVarRestore::set("CODEWHALE_CONFIG_PATH", tmp.path().join("demo.toml"));
    let primary = tmp.path().join("settings.toml");
    let named = tmp.path().join("demo.toml.settings.toml");
    let old_tui = tmp.path().join("tui.toml");
    std::fs::write(&primary, "max_input_history = 77\n").unwrap();
    std::fs::write(&old_tui, "theme = 'light'\n").unwrap();
    let original = "# untouched\nfuture_field = 'keep' # keep too\n";
    std::fs::write(&named, original).unwrap();
    assert_eq!(Settings::path().unwrap(), named);
    Settings::edit_persisted_key("history", Some("25")).unwrap();
    let saved = Settings::load_persisted_read_only().unwrap();
    assert_eq!(saved.value("max_history").as_deref(), Some("25"));
    assert!(saved.is_set("history"));
    assert!(!saved.is_set("calm_mode"));
    assert!(Settings::edit_persisted_key("history", Some("invalid")).is_err());
    assert!(Settings::remove_observed_override("history", Some("24")).is_err());
    assert_eq!(
        Settings::load_persisted()
            .unwrap()
            .value("history")
            .as_deref(),
        Some("25")
    );
    Settings::remove_observed_override("history", Some("25")).unwrap();
    assert!(!Settings::load_persisted().unwrap().is_set("history"));
    Settings::edit_persisted_key("max_history", None).unwrap();
    Settings::edit_persisted_key("history", None).unwrap();
    assert_eq!(std::fs::read_to_string(&named).unwrap(), original);
    assert_eq!(
        std::fs::read_to_string(&primary).unwrap(),
        "max_input_history = 77\n"
    );
    assert!(old_tui.exists());
    assert!(
        !Settings::load_persisted_read_only()
            .unwrap()
            .is_set("history")
    );
    Settings::edit_persisted_key("work_surface", Some("top")).unwrap();
    assert_eq!(
        Settings::load_persisted_read_only()
            .unwrap()
            .work_surface_placement,
        "top"
    );
}

#[test]
fn explicit_launch_settings_scope_reaches_interactive_writer_threads() {
    const CHILD: &str = "CODEWHALE_TEST_LAUNCH_SETTINGS";
    if let Some(root) = std::env::var_os(CHILD) {
        crate::test_support::resolve_state_from_environment();
        Settings::select_launch_config(Path::new("example.toml")).unwrap();
        assert_eq!(Settings::load().unwrap().theme, "light");
        std::thread::spawn(|| Settings::transact(|prefs| prefs.set("theme", "dark")))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(Settings::load_persisted_read_only().unwrap().theme, "dark");
        assert_eq!(
            Settings::path().unwrap(),
            Path::new(&root)
                .canonicalize()
                .unwrap()
                .join("example.toml.settings.toml")
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let profile = root.join("global");
    std::fs::create_dir(&profile).unwrap();
    let global = profile.join("settings.toml");
    let ambient = root.join("settings.toml");
    let sentinel = "theme = 'underwater'\n";
    std::fs::write(&global, sentinel).unwrap();
    std::fs::write(&ambient, sentinel).unwrap();
    std::fs::write(root.join("example.toml.settings.toml"), "theme = 'light'\n").unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "settings::tests::explicit_launch_settings_scope_reaches_interactive_writer_threads",
        ])
        .current_dir(root)
        .env(CHILD, root)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("CODEWHALE_HOME", &profile)
        .env("CODEWHALE_CONFIG_PATH", root.join("config.toml"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    assert!(
        std::fs::read_to_string(root.join("example.toml.settings.toml"))
            .unwrap()
            .contains("theme = \"dark\"")
    );
    assert_eq!(std::fs::read_to_string(global).unwrap(), sentinel);
    assert_eq!(std::fs::read_to_string(ambient).unwrap(), sentinel);
}

#[test]
fn settings_path_defaults_to_codewhale_home_for_new_writes() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home = EnvVarRestore::set("CODEWHALE_HOME", tmp.path().join(".codewhale"));
    let _home = EnvVarRestore::set("HOME", tmp.path());

    let got = Settings::path().expect("settings path");

    assert_eq!(got, tmp.path().join(".codewhale").join("settings.toml"));
}

#[test]
fn settings_path_prefers_codewhale_home_even_when_legacy_exists() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let legacy_dir = tmp.path().join(".deepseek");
    std::fs::create_dir_all(&legacy_dir).expect("legacy dir");
    std::fs::write(legacy_dir.join("settings.toml"), "low_motion = true\n")
        .expect("legacy settings");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home = EnvVarRestore::set("CODEWHALE_HOME", tmp.path().join(".codewhale"));
    let _home = EnvVarRestore::set("HOME", tmp.path());

    let got = Settings::path().expect("settings path");

    assert_eq!(got, tmp.path().join(".codewhale").join("settings.toml"));
}

#[test]
fn settings_load_ignores_legacy_deepseek_home_without_explicit_home() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let primary = tmp.path().join(".codewhale").join("settings.toml");
    let legacy_dir = tmp.path().join(".deepseek");
    let legacy_home = legacy_dir.join("settings.toml");
    std::fs::create_dir_all(&legacy_dir).expect("legacy dir");
    std::fs::write(&legacy_home, "low_motion = true\n").expect("legacy settings");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home = EnvVarRestore::remove("CODEWHALE_HOME");
    let _home = EnvVarRestore::set("HOME", tmp.path());

    let loaded = Settings::load_persisted().expect("load persisted settings");

    assert!(
        !loaded.low_motion,
        "the legacy ~/.deepseek root is migrated at startup, not read directly"
    );
    assert!(
        !primary.exists(),
        "settings load must not copy legacy-root settings into the primary path"
    );
    assert!(
        legacy_home.is_file(),
        "legacy settings stay for startup migration"
    );
}

#[test]
fn settings_load_read_only_ignores_legacy_home_without_creating_primary() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let primary = tmp.path().join(".codewhale").join("settings.toml");
    let legacy = tmp.path().join(".deepseek").join("settings.toml");
    let legacy_bytes = b"default_mode = \"plan\"\nlow_motion = false\nfancy_animations = true\n";
    std::fs::create_dir_all(legacy.parent().expect("legacy parent")).expect("legacy directory");
    std::fs::write(&legacy, legacy_bytes).expect("legacy settings");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home = EnvVarRestore::remove("CODEWHALE_HOME");
    let _home = EnvVarRestore::set("HOME", tmp.path());
    let _no_animations = EnvVarRestore::set("NO_ANIMATIONS", "1");

    let loaded = Settings::load_read_only().expect("read-only settings load");

    assert_ne!(
        loaded.default_mode, "plan",
        "the legacy ~/.deepseek root is not read by diagnostics"
    );
    assert!(
        !loaded.fancy_animations,
        "environment overlays still apply to default settings"
    );
    assert!(
        !primary.exists(),
        "a diagnostic settings read must not create the primary settings path"
    );
    assert_eq!(
        std::fs::read(&legacy).expect("legacy settings after read"),
        legacy_bytes,
        "a diagnostic settings read must not rewrite the legacy settings file"
    );
}

#[test]
fn legacy_route_preferences_ignore_project_settings_and_runtime_overlays() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let global = tmp.path().join("global");
    let project = tmp.path().join("project");
    std::fs::create_dir_all(&global).expect("global directory");
    std::fs::create_dir_all(&project).expect("project directory");
    let global_bytes =
        b"default_provider = \"zai\"\nlow_motion = false\n[provider_models]\nzai = \"GLM-5.3\"\n";
    let project_bytes = b"default_provider = \"openai\"\nlow_motion = false\n[provider_models]\nopenai = \"project-model\"\n";
    let global_settings = global.join(SETTINGS_FILE_NAME);
    let project_settings = project.join(SETTINGS_FILE_NAME);
    std::fs::write(&global_settings, global_bytes).expect("global settings");
    std::fs::write(&project_settings, project_bytes).expect("project settings");
    let _global_home = EnvVarRestore::set("CODEWHALE_HOME", &global);
    let _config_override = EnvVarRestore::set("CODEWHALE_CONFIG_PATH", project.join("config.toml"));
    let _legacy_override = EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", project.join("config.toml"));
    let _no_animations = EnvVarRestore::set("NO_ANIMATIONS", "1");

    let legacy =
        Settings::load_legacy_route_preferences_read_only().expect("global legacy preferences");
    assert_eq!(legacy.default_provider.as_deref(), Some("zai"));
    assert_eq!(
        legacy
            .provider_models
            .as_ref()
            .and_then(|models| models.get("zai"))
            .map(String::as_str),
        Some("GLM-5.3")
    );
    assert!(
        !legacy.low_motion,
        "migration must read the persisted value"
    );
    let ordinary = Settings::load_read_only().expect("ordinary project settings");
    assert_eq!(ordinary.default_provider.as_deref(), Some("openai"));
    assert!(
        ordinary.low_motion,
        "ordinary runtime overlays are unchanged"
    );
    assert_eq!(
        std::fs::read(&global_settings).expect("unchanged global settings"),
        global_bytes
    );
    assert_eq!(
        std::fs::read(&project_settings).expect("unchanged project settings"),
        project_bytes
    );

    std::fs::remove_file(&global_settings).expect("remove fixture global settings");
    let missing =
        Settings::load_legacy_route_preferences_read_only().expect("missing global preferences");
    assert_eq!(missing.default_provider, None);
    assert!(missing.provider_models.is_none());
    assert!(
        !global_settings.exists(),
        "migration reads must not create settings"
    );
    assert!(!global.join("config.toml").exists());
    assert!(!project.join("config.toml").exists());
}

#[test]
fn project_path_guard_does_not_authorize_global_legacy_settings_reads() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _config_override =
        EnvVarRestore::set("CODEWHALE_CONFIG_PATH", tmp.path().join("config.toml"));
    let _global_home = EnvVarRestore::remove("CODEWHALE_HOME");
    let _home = EnvVarRestore::remove("HOME");
    let _userprofile = EnvVarRestore::remove("USERPROFILE");

    assert_eq!(
        settings_path_candidates_for_scope(false),
        (
            Some(crate::test_support::unsealed_test_state_root().join(SETTINGS_FILE_NAME)),
            None,
            None,
        ),
        "a project-only test must stay isolated when reading global preferences"
    );
}

#[test]
fn settings_load_migrates_platform_legacy_fallback_into_codewhale_home_without_explicit_home() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let primary = tmp.path().join(".codewhale").join("settings.toml");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home =
        EnvVarRestore::set("CODEWHALE_HOME", primary.parent().expect("primary parent"));
    let legacy_config_dir = tmp
        .path()
        .join("platform-config")
        .join("deepseek")
        .join("settings.toml");
    std::fs::create_dir_all(legacy_config_dir.parent().expect("parent"))
        .expect("legacy config dir");
    std::fs::write(&legacy_config_dir, "low_motion = true\n").expect("legacy settings");

    // Exercise the same load and migration path with explicit candidates.
    // `dirs::config_dir()` uses the Win32 known-folder API on Windows, so
    // APPDATA/XDG environment overrides cannot isolate that process-global
    // location in a parallel test runner.
    let loaded = Settings::load_persisted_from_candidates(
        Some(primary.clone()),
        None,
        Some(legacy_config_dir),
    )
    .expect("load persisted settings");

    assert!(loaded.low_motion, "legacy settings should still be read");
    assert!(
        primary.exists(),
        "legacy fallback should be copied into primary"
    );
    let display = loaded.display(codewhale_localization::Locale::En);
    assert!(
        display.contains(&format!("Config file: {}", primary.display())),
        "settings display should surface the canonical codewhale path:\n{display}"
    );
}

#[test]
fn settings_load_ignores_legacy_files_when_codewhale_home_is_explicit() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let explicit_home = tmp.path().join("isolated-codewhale");
    let legacy_dir = tmp.path().join(".deepseek");
    std::fs::create_dir_all(&legacy_dir).expect("legacy dir");
    std::fs::write(
        legacy_dir.join("settings.toml"),
        "theme = \"dracula\"\ncomposer_density = \"spacious\"\nsidebar_width_percent = 42\n",
    )
    .expect("legacy settings");
    let _config_override = EnvVarRestore::remove("DEEPSEEK_CONFIG_PATH");
    let _codewhale_home = EnvVarRestore::set("CODEWHALE_HOME", &explicit_home);
    let _home = EnvVarRestore::set("HOME", tmp.path());

    let loaded = Settings::load().expect("load settings");

    assert_eq!(
        loaded.theme, "underwater",
        "explicit CODEWHALE_HOME must not inherit ambient legacy settings"
    );
    assert_eq!(
        loaded.composer_density, "comfortable",
        "explicit CODEWHALE_HOME must not inherit ambient legacy settings"
    );
    assert_eq!(
        loaded.sidebar_width_percent, 28,
        "explicit CODEWHALE_HOME must not inherit ambient legacy settings"
    );
    assert!(
        !explicit_home.join("settings.toml").exists(),
        "ambient legacy settings must not be migrated into explicit CODEWHALE_HOME"
    );
}

#[test]
fn settings_load_migrates_legacy_saved_auto_sidebar_focus_to_rail() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    std::fs::write(&settings_path, "sidebar_focus = \"auto\"\n").expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    // A settings.toml that only names `sidebar_focus = "auto"` — the
    // shipped default — must not silently earn an always-on rail strip.
    assert_eq!(loaded.rail_panel, "tasks");
    assert_eq!(loaded.work_surface_placement, "top");
}

#[test]
fn settings_load_migrates_hidden_sidebar_to_rail_off() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    std::fs::write(&settings_path, "sidebar_focus = \"hidden\"\n").expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    assert_eq!(loaded.work_surface_placement, "off");
}

#[test]
fn hidden_legacy_sidebar_does_not_override_an_explicit_new_rail_placement() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let settings_path = tmp.path().join("settings.toml");
    std::fs::write(
        &settings_path,
        "sidebar_focus = \"hidden\"\nwork_surface_placement = \"left\"\n",
    )
    .expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    assert_eq!(loaded.work_surface_placement, "left");
}

/// The dead `tui.toml` store is folded into `settings.toml` on load: a
/// value settings.toml does not own is adopted, a value it owns wins, the
/// original bytes are moved aside, and unmappable keys are named.
#[test]
fn tui_toml_theme_is_folded_when_settings_toml_is_silent() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        tmp.path().join("settings.toml"),
        "cost_currency = \"usd\"\n",
    )
    .expect("settings");
    let prefs_path = tmp.path().join("tui.toml");
    std::fs::write(&prefs_path, "theme = \"light\"\n").expect("tui prefs");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    assert_eq!(loaded.theme, "light");
    let receipt = loaded.tui_prefs_migration().expect("receipt");
    assert_eq!(
        receipt.folded,
        vec![("theme".to_string(), "light".to_string())]
    );
    assert!(receipt.kept.is_empty());
    assert!(!prefs_path.exists(), "original must be moved aside");
    let backup = receipt.backup.as_ref().expect("backup path");
    assert_eq!(
        std::fs::read_to_string(backup).expect("backup readable"),
        "theme = \"light\"\n",
        "backup keeps the original bytes"
    );
    // The fold is only real once settings.toml owns it on disk.
    let persisted =
        std::fs::read_to_string(tmp.path().join("settings.toml")).expect("settings.toml");
    assert!(persisted.contains("light"), "not persisted: {persisted}");
}

#[test]
fn explicit_settings_theme_wins_over_tui_toml_and_the_receipt_says_so() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("settings.toml"), "theme = \"dark\"\n").expect("settings");
    std::fs::write(tmp.path().join("tui.toml"), "theme = \"light\"\n").expect("tui prefs");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    assert_eq!(loaded.theme, "dark");
    let receipt = loaded.tui_prefs_migration().expect("receipt");
    assert!(receipt.folded.is_empty());
    assert_eq!(
        receipt.kept,
        vec![("theme".to_string(), "light".to_string(), "dark".to_string())]
    );
    assert!(
        !receipt.lines(codewhale_localization::Locale::En).is_empty(),
        "a disagreement must be sayable"
    );
}

#[test]
fn tui_toml_keys_without_a_setting_are_quarantined_never_dropped() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let prefs_path = tmp.path().join("tui.toml");
    std::fs::write(
        &prefs_path,
        "theme = \"light\"\nfont_size = 14\n\n[keybinds]\nsubmit = \"ctrl+enter\"\n",
    )
    .expect("tui prefs");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    let receipt = loaded.tui_prefs_migration().expect("receipt");
    assert_eq!(receipt.quarantined, vec!["font_size", "keybinds"]);
    let backup = receipt.backup.as_ref().expect("backup path");
    let preserved = std::fs::read_to_string(backup).expect("backup readable");
    assert!(preserved.contains("font_size = 14"), "{preserved}");
    assert!(preserved.contains("ctrl+enter"), "{preserved}");
    let line = receipt
        .lines(codewhale_localization::Locale::En)
        .join(" ")
        .to_lowercase();
    assert!(line.contains("font_size"), "{line}");
    assert!(line.contains("keybinds"), "{line}");
}

#[test]
fn an_unparseable_tui_toml_is_parked_whole_rather_than_guessed_at() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("tui.toml"), "theme = \n").expect("tui prefs");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");

    let receipt = loaded.tui_prefs_migration().expect("receipt");
    assert_eq!(receipt.quarantined, vec!["tui.toml"]);
    assert!(receipt.folded.is_empty());
    assert!(receipt.backup.is_some(), "bytes must survive");
}

#[test]
fn a_read_only_load_never_moves_tui_toml_aside() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    let prefs_path = tmp.path().join("tui.toml");
    std::fs::write(&prefs_path, "theme = \"light\"\n").expect("tui prefs");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load_read_only().expect("read-only load");

    assert_eq!(loaded.theme, "light");
    assert!(prefs_path.exists(), "diagnostics must not mutate the disk");
}

#[test]
fn a_second_backup_never_clobbers_the_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let prefs_path = tmp.path().join("tui.toml");
    std::fs::write(&prefs_path, "theme = \"light\"\n").expect("first");
    let first = back_up_tui_prefs(&prefs_path).expect("first backup");
    std::fs::write(&prefs_path, "theme = \"dark\"\n").expect("second");
    let second = back_up_tui_prefs(&prefs_path).expect("second backup");

    assert_ne!(first, second);
    assert_eq!(
        std::fs::read_to_string(&first).unwrap(),
        "theme = \"light\"\n"
    );
    assert_eq!(
        std::fs::read_to_string(&second).unwrap(),
        "theme = \"dark\"\n"
    );
}

/// A successful `set()` marks the canonical key as session-supplied,
/// whatever spelling was used; aliases report the same layer as the row.
/// A rejected value marks nothing.
#[test]
fn set_marks_session_provenance_for_every_spelling() {
    let cases: &[(&[&str], &str)] = &[
        (&["auto_compact", "compact"], "true"),
        (
            &["auto_compact_threshold_percent", "auto_compact_threshold"],
            "80",
        ),
        (&["calm_mode", "calm"], "true"),
        (
            &["tool_collapse", "tool_collapse_mode", "collapse"],
            "expanded",
        ),
        (&["low_motion", "motion"], "true"),
        (&["fancy_animations", "fancy", "animations"], "true"),
        (&["focus_texture", "texture"], "grain"),
        (
            &["work_surface_placement", "work_surface", "work_rail"],
            "left",
        ),
        (&["rail_panel", "rail"], "tasks"),
        (&["work_surface_top_height", "work_top_height"], "8"),
        (&["work_surface_side_width", "work_side_width"], "40"),
        (&["bracketed_paste", "paste"], "true"),
        (&["paste_burst_detection", "paste_burst"], "true"),
        (&["mention_menu_limit", "mention_limit"], "64"),
        (
            &[
                "mention_walk_depth",
                "mention_depth",
                "completions_walk_depth",
            ],
            "5",
        ),
        (
            &["mention_menu_behavior", "mention_behavior", "mention_menu"],
            "fuzzy",
        ),
        (&["show_thinking", "thinking"], "true"),
        (&["thinking_default_expanded", "thinking_expanded"], "true"),
        (&["thinking_preview_lines", "thinking_preview"], "3"),
        (&["thinking_highlight", "reasoning_highlight"], "true"),
        (&["help_expand_groups", "help_expanded"], "true"),
        (&["pin_last_prompt", "pin_prompt"], "true"),
        (&["show_tool_details", "tool_details"], "true"),
        (&["inline_diffs", "inline_diff", "diffs"], "off"),
        (
            &[
                "inline_diff_external_paths",
                "inline_diff_external",
                "external_paths",
            ],
            "true",
        ),
        (&["locale", "language"], "en"),
        (&["theme", "ui_theme"], "terminal"),
        (&["background_color", "background", "bg"], "#1a1b26"),
        (&["composer_density", "composer"], "compact"),
        (&["composer_border", "border"], "true"),
        (
            &["composer_multiline_mode", "multiline_mode", "multiline"],
            "true",
        ),
        (&["composer_vim_mode", "vim_mode", "vim"], "vim"),
        (&["transcript_spacing", "spacing"], "compact"),
        (&["status_indicator", "indicator"], "off"),
        (&["synchronized_output", "sync_output", "sync"], "off"),
        (&["workspace_follow_symlinks", "follow_symlinks"], "true"),
        (&["default_mode", "mode"], "plan"),
        (&["context_panel", "context", "session_panel"], "true"),
        (&["sessions_rail", "sessions_panel", "session_rail"], "true"),
        (&["agent_view_on_start", "agent_view"], "true"),
        (&["session_auto_resume", "auto_resume"], "true"),
        (&["archive_idle"], "7"),
        (&["cost_currency", "currency"], "cny"),
        (&["max_history", "history"], "50"),
        (&["reasoning_effort", "effort"], "low"),
        (&["permission_posture", "permissions"], "ask"),
        (
            &["sandbox_mode", "sandbox", "filesystem_sandbox"],
            "read-only",
        ),
        (&["whale_name"], "Moby"),
        (&["whale_color", "whale_colour"], "harbor"),
    ];
    for (spellings, value) in cases {
        let canonical = spellings[0];
        // `config set`, `/config` and `config doctor` route and suggest
        // from the schema by this canonical key; a `/set` spelling with
        // no declaration would be settable but unplaceable.
        assert!(
            codewhale_config::setting(canonical).is_some(),
            "`/set {canonical}` is accepted but undeclared in SETTINGS_SCHEMA"
        );
        for spelling in *spellings {
            assert_eq!(
                Settings::canonical_key(spelling),
                Some(canonical),
                "{spelling}"
            );
            let mut settings = Settings::default();
            assert_eq!(settings.provenance(canonical), Layer::Default);
            settings
                .set(spelling, value)
                .unwrap_or_else(|error| panic!("set({spelling}) rejected: {error:#}"));
            assert_eq!(
                settings.provenance(canonical),
                Layer::SessionOverride,
                "{spelling} did not mark {canonical} as session"
            );
            assert_eq!(
                settings.provenance(spelling),
                Layer::SessionOverride,
                "{spelling} does not resolve to its own layer"
            );
        }
    }
    // `default_model` has no provenance case above; check its spellings too.
    for spelling in ["default_model", "model"] {
        let canonical = Settings::canonical_key(spelling).expect("model spelling");
        assert!(codewhale_config::setting(canonical).is_some(), "{spelling}");
    }
}

#[test]
fn set_rejection_marks_no_provenance() {
    let mut settings = Settings::default();
    assert!(settings.set("theme", "not-a-theme").is_err());
    assert_eq!(settings.provenance("theme"), Layer::Default);
    assert!(settings.set("no_such_key", "1").is_err());
    assert_eq!(settings.provenance("no_such_key"), Layer::Default);
}

/// Keys the document named load as user config; the rest are default.
#[test]
fn load_marks_explicit_keys_as_user_config() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("settings.toml"), "theme = \"light\"\n").expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");
    assert_eq!(loaded.provenance("theme"), Layer::UserConfig);
    assert_eq!(loaded.provenance("locale"), Layer::Default);
}

/// `/settings` names the keys the load owns, so the text surface says
/// what the user set instead of printing defaults silently.
#[test]
fn display_names_user_configured_keys() {
    let _g = config_path_test_guard();
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("settings.toml"), "theme = \"light\"\n").expect("settings");
    let _config_override =
        EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", tmp.path().join("config.toml"));

    let loaded = Settings::load().expect("load settings");
    let text = loaded.display(codewhale_localization::Locale::En);
    assert!(text.contains("from settings.toml: theme"), "{text}");
    assert!(!text.contains("session override"), "{text}");

    let mut session = Settings::default();
    session.set("locale", "en").expect("set locale");
    let text = session.display(codewhale_localization::Locale::En);
    assert!(text.contains("session override: locale"), "{text}");
}

#[test]
fn settings_save_preserves_comments() {
    let _g = config_path_test_guard();
    let tmp = std::env::temp_dir().join("dst_settings_comment_test");
    std::fs::create_dir_all(&tmp).unwrap();
    let config_file = tmp.join("config.toml");
    let _config_override = EnvVarRestore::set("DEEPSEEK_CONFIG_PATH", &config_file);

    // settings.toml lives next to config.toml
    let settings_path = tmp.join("settings.toml");
    std::fs::write(
        &settings_path,
        "# my setting\ncost_currency = \"usd\"\n# trailing\n",
    )
    .unwrap();

    // Load the existing file so we have a real struct to modify.
    let mut settings = Settings::load().expect("load settings");
    settings.cost_currency = "cny".to_string();
    settings.save().expect("save should succeed");

    let body = std::fs::read_to_string(&settings_path).expect("read settings.toml");
    assert!(body.contains("# my setting"), "comment lost: {body}");
    assert!(body.contains("# trailing"), "trailing lost: {body}");
    assert!(body.contains("cny"), "new value not written: {body}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn pinned_models_are_exact_ordered_and_round_trip() {
    let mut settings = Settings::default();
    assert!(settings.toggle_pinned_model("zai", "glm-5.2"));
    assert!(settings.toggle_pinned_model("openrouter", "glm-5.2"));
    assert_eq!(settings.pinned_models[0].provider, "zai");
    assert!(settings.move_pinned_model("openrouter", "glm-5.2", -1));
    assert_eq!(settings.pinned_models[0].provider, "openrouter");
    settings.pinned_models[0].label = Some("fast".to_string());
    let encoded = toml::to_string(&settings).unwrap();
    let decoded: Settings = toml::from_str(&encoded).unwrap();
    assert_eq!(decoded.pinned_models, settings.pinned_models);
    assert!(!settings.toggle_pinned_model("openrouter", "glm-5.2"));
    assert_eq!(settings.pinned_models.len(), 1);
}

#[test]
fn archive_idle_is_opt_in_and_accepts_only_the_supported_windows() {
    let mut settings = Settings::default();
    assert_eq!(settings.archive_idle, "never");
    for value in ["1", "3", "7", "30", "never"] {
        settings.set("archive_idle", value).unwrap();
        let saved = toml::to_string(&settings).unwrap();
        let loaded: Settings = toml::from_str(&saved).unwrap();
        assert_eq!(loaded.archive_idle, value);
    }
    for value in ["", "yes", "0", "2", "-1", "300"] {
        assert!(settings.set("archive_idle", value).is_err());
        assert_eq!(settings.archive_idle, "never");
    }
}
