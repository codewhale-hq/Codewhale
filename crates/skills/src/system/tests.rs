use super::*;
use tempfile::TempDir;

fn skill_file(tmp: &TempDir, name: &str) -> std::path::PathBuf {
    tmp.path().join(name).join("SKILL.md")
}

fn skill_dir(tmp: &TempDir, name: &str) -> std::path::PathBuf {
    tmp.path().join(name)
}

fn marker_file(tmp: &TempDir) -> std::path::PathBuf {
    tmp.path().join(".system-installed-version")
}

// ── fresh install ─────────────────────────────────────────────────────────

#[test]
fn fresh_install_creates_bundled_skills_and_marker() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS {
        assert!(
            skill_file(&tmp, skill.name).exists(),
            "{} SKILL.md should be created",
            skill.name
        );
    }
    assert!(marker_file(&tmp).exists(), "marker should be created");

    let ver = fs::read_to_string(marker_file(&tmp)).unwrap();
    assert_eq!(ver.trim(), BUNDLED_SKILL_VERSION);
    let untouched = tmp.path().join("none");
    let none = BundledSkillsConfig {
        install: Some(BundledSkillsInstall::None),
        ..Default::default()
    };
    install_system_skills(&untouched, &none).unwrap();
    assert!(!untouched.exists());
    let before = fs::read(marker_file(&tmp)).unwrap();
    fs::write(skill_file(&tmp, "debug"), "manual").unwrap();
    install_system_skills(tmp.path(), &none).unwrap();
    assert_eq!(fs::read(marker_file(&tmp)).unwrap(), before);
    assert_eq!(
        fs::read_to_string(skill_file(&tmp, "debug")).unwrap(),
        "manual"
    );
    let selected = tmp.path().join("selected");
    let policy = BundledSkillsConfig {
        install: Some(BundledSkillsInstall::All),
        selected: Some(vec!["documents".into(), "debug".into()]),
        disabled: Some(vec!["debug".into()]),
        ..Default::default()
    };
    install_system_skills(&selected, &policy).unwrap();
    assert!(selected.join("docx/SKILL.md").is_file());
    assert!(selected.join("documents/SKILL.md").is_file());
    assert!(!selected.join("debug").exists());
    assert!(!selected.join("pdf").exists());
    assert_eq!(fs::read_dir(&selected).unwrap().count(), 3);
    fs::remove_dir_all(selected.join("docx")).unwrap();
    install_system_skills(&selected, &policy).unwrap();
    assert!(selected.join("docx/SKILL.md").is_file());
    fs::write(selected.join("docx/SKILL.md"), "user-edited").unwrap();
    fs::write(selected.join("documents/.installed-from"), "managed").unwrap();
    fs::write(selected.join("documents/SKILL.md"), "managed-body").unwrap();
    install_system_skills(&selected, &policy).unwrap();
    assert_eq!(
        fs::read_to_string(selected.join("docx/SKILL.md")).unwrap(),
        "user-edited"
    );
    assert_eq!(
        fs::read_to_string(selected.join("documents/SKILL.md")).unwrap(),
        "managed-body"
    );
    #[cfg(unix)]
    {
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("SKILL.md"), "outside untouched").unwrap();
        let linked = tmp.path().join("linked");
        fs::create_dir_all(&linked).unwrap();
        std::os::unix::fs::symlink(&outside, linked.join("docx")).unwrap();
        assert!(install_system_skills(&linked, &policy).is_err());
        assert_eq!(
            fs::read_to_string(outside.join("SKILL.md")).unwrap(),
            "outside untouched"
        );
        let marker_link = tmp.path().join("marker-link");
        fs::create_dir_all(&marker_link).unwrap();
        std::os::unix::fs::symlink(
            outside.join("SKILL.md"),
            marker_link.join(".system-installed-version"),
        )
        .unwrap();
        assert!(install_system_skills(&marker_link, &policy).is_err());
        assert_eq!(fs::read_dir(marker_link).unwrap().count(), 1);
        assert_eq!(
            fs::read_to_string(outside.join("SKILL.md")).unwrap(),
            "outside untouched"
        );
    }
}

#[test]
fn bundled_integration_skills_use_current_codewhale_commands_and_paths() {
    assert!(MCP_BUILDER_BODY.contains("codewhale mcp"));
    assert!(!MCP_BUILDER_BODY.contains("deepseek mcp"));
    assert!(SKILL_CREATOR_BODY.contains("<workspace>/.codewhale/skills"));
    assert!(SKILL_CREATOR_BODY.contains("~/.codewhale/skills"));
    assert!(SKILL_INSTALLER_BODY.contains("~/.codewhale/skills"));
    // Bundled skills must name model-visible tools. `read_file` is retired and
    // `File`/`Bash` are hidden compatibility names absent from new catalogs.
    assert!(PDF_BODY.contains("through `bash`"));
    assert!(HELP_BODY.contains("the `read` tool"));
    for (name, body) in [
        ("pdf", PDF_BODY),
        ("help", HELP_BODY),
        ("delegate", DELEGATE_BODY),
        ("best-of-n", BEST_OF_N_BODY),
    ] {
        assert!(
            !body.contains("read_file") && !body.contains("exec_shell"),
            "{name} must not teach a retired tool name"
        );
        assert!(
            !body.contains("`File`") && !body.contains("`Bash`"),
            "{name} must not teach the hidden File/Bash tools"
        );
    }
}

/// #4227 (requested by @JayBeest): the contributor sync/gate/digest skill
/// shipped in generations 8–11 and moved repo-local in generation 12. Its two
/// load-bearing refusals — never move a contributor's HEAD, never touch a
/// dirty tree — must survive any later edit to the retained body.
#[test]
fn contributor_onboarding_is_repo_local_and_keeps_its_refusals() {
    assert!(
        !is_bundled_skill_name("contributor-onboarding"),
        "contributor-onboarding must not ship to every user anymore"
    );

    let body = include_str!("../../../../docs/skills/contributor-onboarding/SKILL.md");
    assert!(body.contains("invocation: explicit-only"));
    // Read-only by default: sync is proposed, never performed.
    assert!(body.contains("Do not run `git fetch`, `git pull`, `git rebase`"));
    assert!(body.contains("Do not stash, discard, reset, or commit a dirty tree"));
    // The gate is quoted from CI rather than paraphrased, and the digest is
    // built from files rather than generated.
    assert!(body.contains("cargo clippy --workspace --all-targets --all-features --locked"));
    assert!(body.contains(".github/workflows/ci.yml"));
    assert!(body.contains("Do not call a model provider"));
    // Provider neutrality: the dogfood step sends nothing anywhere.
    assert!(body.contains("./target/release/codewhale exec --help"));
    assert!(body.contains("Never select a provider for them"));
    // Contributor credit is part of the skill's own contract.
    assert!(body.contains("@JayBeest"));
}

/// A generation-11 install carries a bundled `contributor-onboarding` copy.
/// Generation 12 stops shipping it but never deletes by name alone: an
/// installed copy — shipped or user-edited — survives the upgrade, while a
/// fresh generation-12 install never creates one.
#[test]
fn upgrade_to_generation_12_leaves_contributor_onboarding_in_place() {
    let tmp = TempDir::new().unwrap();
    fs::write(marker_file(&tmp), "11").unwrap();
    let dir = skill_dir(&tmp, "contributor-onboarding");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        include_str!("../../../../docs/skills/contributor-onboarding/SKILL.md"),
    )
    .unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert_eq!(
        fs::read_to_string(skill_file(&tmp, "contributor-onboarding")).unwrap(),
        include_str!("../../../../docs/skills/contributor-onboarding/SKILL.md"),
        "upgrade must leave the installed copy untouched"
    );
    assert_eq!(
        fs::read_to_string(marker_file(&tmp)).unwrap().trim(),
        BUNDLED_SKILL_VERSION
    );

    let fresh = TempDir::new().unwrap();
    install_system_skills(fresh.path(), &Default::default()).unwrap();
    assert!(
        !skill_file(&fresh, "contributor-onboarding").exists(),
        "fresh installs must not receive the repo-local skill"
    );
}

/// Generation 13 trims `social-media` and `health` from the bundle and moves
/// `feedback` repo-local. None of the three may ship to new installs; a
/// generation-12 `feedback` copy is left in place, never deleted by name.
#[test]
fn generation_13_trims_pack_and_feedback_goes_repo_local() {
    for name in ["social-media", "health", "feedback"] {
        assert!(
            !is_bundled_skill_name(name),
            "{name} must not ship in generation 13"
        );
    }

    let tmp = TempDir::new().unwrap();
    fs::write(marker_file(&tmp), "12").unwrap();
    let dir = skill_dir(&tmp, "feedback");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("SKILL.md"),
        include_str!("../../../../docs/skills/feedback/SKILL.md"),
    )
    .unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert_eq!(
        fs::read_to_string(skill_file(&tmp, "feedback")).unwrap(),
        include_str!("../../../../docs/skills/feedback/SKILL.md"),
        "upgrade must leave the installed feedback copy untouched"
    );

    let fresh = TempDir::new().unwrap();
    install_system_skills(fresh.path(), &Default::default()).unwrap();
    for name in ["social-media", "health", "feedback"] {
        assert!(
            !skill_file(&fresh, name).exists(),
            "fresh installs must not receive {name}"
        );
    }
}

#[test]
fn generation_24_moves_lifestyle_skills_to_optional_marketplace_pack() {
    let lifestyle = [
        "flights",
        "image-search",
        "money",
        "photos",
        "podcast",
        "shopping",
        "spotify",
        "tts",
    ];
    for name in lifestyle {
        assert!(
            !is_bundled_skill_name(name),
            "{name} must not ship in generation 24 default bundle"
        );
    }

    let tmp = TempDir::new().unwrap();
    fs::write(marker_file(&tmp), "23").unwrap();
    let photos_dir = skill_dir(&tmp, "photos");
    fs::create_dir_all(&photos_dir).unwrap();
    fs::write(
        photos_dir.join("SKILL.md"),
        "---\nname: photos\ndescription: Personal photos workflow\n---\nKeep my instructions.",
    )
    .unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();
    assert_eq!(
        fs::read_to_string(skill_file(&tmp, "photos")).unwrap(),
        "---\nname: photos\ndescription: Personal photos workflow\n---\nKeep my instructions.",
        "upgrade must leave existing installed lifestyle skill copies untouched"
    );

    let fresh = TempDir::new().unwrap();
    install_system_skills(fresh.path(), &Default::default()).unwrap();
    for name in lifestyle {
        assert!(
            !skill_file(&fresh, name).exists(),
            "fresh installs must not receive {name}"
        );
    }
}

#[test]
fn fresh_install_skills_parse_for_discovery() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    let registry = crate::SkillRegistry::discover(tmp.path());
    assert!(
        registry.warnings().is_empty(),
        "bundled skills should parse cleanly: {:?}",
        registry.warnings()
    );

    for skill in BUNDLED_SKILLS {
        let parsed = registry
            .get(skill.name)
            .unwrap_or_else(|| panic!("{} should be discoverable", skill.name));
        assert!(
            !parsed.description.is_empty(),
            "{} should include model-visible description",
            skill.name
        );
    }
}

#[test]
fn corrupt_marker_is_repaired_without_overwriting_user_skill_body() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    let user_body = "user-edited body";
    fs::write(skill_file(&tmp, "delegate"), user_body).unwrap();
    fs::remove_dir_all(skill_dir(&tmp, "skill-creator")).unwrap();
    fs::write(marker_file(&tmp), "not-a-version").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert_eq!(
        fs::read_to_string(skill_file(&tmp, "delegate")).unwrap(),
        user_body
    );
    assert!(skill_file(&tmp, "skill-creator").exists());
    assert_eq!(
        fs::read_to_string(marker_file(&tmp)).unwrap().trim(),
        BUNDLED_SKILL_VERSION
    );
}

#[test]
fn directory_marker_is_refused_and_user_skills_are_preserved() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    let user_body = "user-edited body";
    fs::write(skill_file(&tmp, "delegate"), user_body).unwrap();
    fs::remove_dir_all(skill_dir(&tmp, "skill-creator")).unwrap();
    fs::remove_file(marker_file(&tmp)).unwrap();
    fs::create_dir(marker_file(&tmp)).unwrap();
    fs::write(marker_file(&tmp).join("stale-entry"), "stale").unwrap();

    assert!(install_system_skills(tmp.path(), &Default::default()).is_err());

    assert_eq!(
        fs::read_to_string(skill_file(&tmp, "delegate")).unwrap(),
        user_body
    );
    assert!(!skill_file(&tmp, "skill-creator").exists());
    assert_eq!(
        fs::read_to_string(marker_file(&tmp).join("stale-entry")).unwrap(),
        "stale"
    );
}

#[test]
fn invalid_marker_is_repaired_even_when_no_skill_body_changes() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    fs::write(marker_file(&tmp), "").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert_eq!(
        fs::read_to_string(marker_file(&tmp)).unwrap().trim(),
        BUNDLED_SKILL_VERSION
    );
}

#[test]
fn bundled_catalog_has_two_complete_truthful_tiers() {
    for skill in BUNDLED_SKILLS {
        assert!(
            bundled_skill_tier(skill.name).is_some(),
            "{} must have a picker tier",
            skill.name
        );
    }
    assert_eq!(
        bundled_skill_tier("best-of-n"),
        Some(BundledSkillTier::CoreAgentic)
    );
    assert_eq!(
        bundled_skill_tier("pdf"),
        Some(BundledSkillTier::FormatTooling)
    );
    assert_eq!(bundled_skill_tier("user-created"), None);
    assert!(
        !is_bundled_skill_name("imagine"),
        "do not advertise image generation without an image-generation tool"
    );
}

// ── idempotence ───────────────────────────────────────────────────────────

#[test]
fn calling_twice_is_idempotent() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS {
        fs::write(
            skill_file(&tmp, skill.name),
            format!("{}-sentinel", skill.name),
        )
        .unwrap();
    }

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS {
        let body = fs::read_to_string(skill_file(&tmp, skill.name)).unwrap();
        assert_eq!(
            body,
            format!("{}-sentinel", skill.name),
            "second install should not overwrite {}",
            skill.name
        );
    }
}

// ── user deleted a directory ──────────────────────────────────────────────

#[test]
fn user_deleted_dir_is_not_recreated() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    // Simulate user deliberately removing one skill directory.
    fs::remove_dir_all(skill_dir(&tmp, "delegate")).unwrap();

    // Re-launch must NOT recreate the deleted directory.
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(
        !skill_file(&tmp, "delegate").exists(),
        "delegate must not be recreated after user deleted it"
    );
    assert!(
        skill_file(&tmp, "skill-creator").exists(),
        "skill-creator should still be present (not deleted by user)"
    );
}

#[test]
fn user_deleted_all_dirs_are_not_recreated() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS {
        fs::remove_dir_all(skill_dir(&tmp, skill.name)).unwrap();
    }

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS {
        assert!(
            !skill_file(&tmp, skill.name).exists(),
            "{} must not be recreated after user deletion",
            skill.name
        );
    }
}

// ── version bump re-installs ──────────────────────────────────────────────

#[test]
fn outdated_marker_triggers_reinstall_of_existing_skills() {
    let tmp = TempDir::new().unwrap();
    // Exact shipped bodies present with old marker: refresh is allowed and
    // newer skills are added. Non-matching user content is preserved
    // elsewhere (see upgrade_preserves_user_modified_bundled_skill_body).
    for skill in BUNDLED_SKILLS.iter().filter(|s| s.introduced_in <= 4) {
        fs::create_dir_all(skill_dir(&tmp, skill.name)).unwrap();
        fs::write(skill_file(&tmp, skill.name), skill.body).unwrap();
    }
    fs::write(marker_file(&tmp), "0").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS {
        assert!(
            skill_file(&tmp, skill.name).exists(),
            "{} should be installed after marker upgrade",
            skill.name
        );
        let content = fs::read_to_string(skill_file(&tmp, skill.name)).unwrap();
        assert_eq!(
            content, skill.body,
            "{} body should match shipped",
            skill.name
        );
    }
    let ver = fs::read_to_string(marker_file(&tmp)).unwrap();
    assert_eq!(ver.trim(), BUNDLED_SKILL_VERSION);

    let old = DELEGATE_BODY
        .replace(
            "integration, and the final review.",
            "integration, and final verification.",
        )
        .replace(
            "ambiguous product decisions, or destructive operations without a clear acceptance criterion.",
            "ambiguous product decisions, destructive operations without a clear acceptance criterion, or final verification.",
        )
        .replace(
            "Routes are optional: a child inherits a working route by default. To choose one, `agent(action:\"roster\")` (no provider request) lists each role's resolved route and the models you may pick.",
            "Choose the route per child from `agent(action:\"roster\")` (no provider request), not from memory. It lists each role's resolved route and the models you may pick.",
        )
        .replace("Give each child a concrete outcome and acceptance criteria. Let it continue until the work is complete or it needs input. Do not invent time, turn or token budgets, or tell it to stop early because a percentage of a budget has elapsed. The runtime carries any limits explicitly configured by the owner.\n\n", "")
        .replace(
            "Verify with the existing checks that provider-specific API key changes do not restart provider onboarding.",
            "Add a regression test showing that provider-specific API key changes do not restart provider onboarding.",
        );
    assert_eq!(
        body_sha256(&old),
        "21e4305ff0784dedad977d0d31257b83772eccc05a6502035ecd9710a8005f62"
    );
    for customized in [false, true] {
        let tmp = TempDir::new().unwrap();
        fs::create_dir_all(skill_dir(&tmp, "delegate")).unwrap();
        let body = if customized {
            format!("{old}\nMy instructions.\n")
        } else {
            old.clone()
        };
        fs::write(skill_file(&tmp, "delegate"), &body).unwrap();
        fs::write(marker_file(&tmp), "18").unwrap();
        install_system_skills(tmp.path(), &Default::default()).unwrap();
        assert_eq!(
            fs::read_to_string(skill_file(&tmp, "delegate")).unwrap(),
            if customized {
                body
            } else {
                DELEGATE_BODY.to_string()
            },
        );
        assert!(!skill_file(&tmp, "debug").exists());
        assert_eq!(
            fs::read_to_string(marker_file(&tmp)).unwrap().trim(),
            BUNDLED_SKILL_VERSION
        );
    }
}

// ── partial previous install ─────────────────────────────────────────────

#[test]
fn version_bump_adds_skills_introduced_after_marker() {
    let tmp = TempDir::new().unwrap();
    // Pre-v5 install: only skills introduced through v4, with exact bodies.
    for skill in BUNDLED_SKILLS.iter().filter(|s| s.introduced_in <= 4) {
        fs::create_dir_all(skill_dir(&tmp, skill.name)).unwrap();
        fs::write(skill_file(&tmp, skill.name), skill.body).unwrap();
    }
    fs::write(marker_file(&tmp), "4").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    for skill in BUNDLED_SKILLS.iter().filter(|s| s.introduced_in == 5) {
        assert!(
            skill_file(&tmp, skill.name).exists(),
            "v5 skill {} should be installed on upgrade",
            skill.name
        );
    }
    // Unchanged exact bodies remain current.
    for skill in BUNDLED_SKILLS.iter().filter(|s| s.introduced_in <= 4) {
        let content = fs::read_to_string(skill_file(&tmp, skill.name)).unwrap();
        assert_eq!(content, skill.body);
    }
    let ver = fs::read_to_string(marker_file(&tmp)).unwrap();
    assert_eq!(ver.trim(), BUNDLED_SKILL_VERSION);
}

#[test]
fn version_bump_from_v8_adds_handoff_without_recreating_deleted_skills() {
    let tmp = TempDir::new().unwrap();
    fs::write(marker_file(&tmp), "8").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(skill_file(&tmp, "handoff").is_file());
    assert!(
        !skill_file(&tmp, "delegate").exists(),
        "an intentionally absent older skill must stay absent"
    );
    assert_eq!(
        fs::read_to_string(marker_file(&tmp)).unwrap().trim(),
        BUNDLED_SKILL_VERSION
    );
}

#[test]
fn version_bump_from_v5_adds_best_of_n_without_recreating_deleted_skills() {
    let tmp = TempDir::new().unwrap();
    fs::write(marker_file(&tmp), "5").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(skill_file(&tmp, "best-of-n").is_file());
    assert!(
        !skill_file(&tmp, "delegate").exists(),
        "an intentionally absent older skill must stay absent"
    );
    assert_eq!(
        fs::read_to_string(marker_file(&tmp)).unwrap().trim(),
        BUNDLED_SKILL_VERSION
    );
}

#[test]
fn version_bump_respects_deleted_existing_skill_while_adding_new_skill() {
    let tmp = TempDir::new().unwrap();

    // Simulate v2 where older bundled skills had been deliberately removed
    // before later versions introduced more system skills.
    fs::write(marker_file(&tmp), "2").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(
        !skill_file(&tmp, "skill-creator").exists(),
        "version bump should not recreate deleted skill-creator"
    );
    assert!(
        !skill_file(&tmp, "delegate").exists(),
        "version bump should not recreate deleted delegate"
    );
    for skill in BUNDLED_SKILLS
        .iter()
        .filter(|skill| skill.introduced_in > 2)
    {
        assert!(
            skill_file(&tmp, skill.name).exists(),
            "version bump should install newly introduced {}",
            skill.name
        );
    }
    let ver = fs::read_to_string(marker_file(&tmp)).unwrap();
    assert_eq!(ver.trim(), BUNDLED_SKILL_VERSION);
}

// ── upgrade ───────────────────────────────────────────────────────────────

#[test]
fn upgrade_from_v4_installs_pack_and_preserves_existing_skills() {
    let tmp = TempDir::new().unwrap();
    // Simulate a v4 install: marker + legacy skill bodies.
    fs::create_dir_all(skill_dir(&tmp, "v4-best-practices")).unwrap();
    fs::write(skill_file(&tmp, "v4-best-practices"), "My legacy workflow").unwrap();
    fs::write(marker_file(&tmp), "4").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(
        skill_dir(&tmp, "v4-best-practices").exists(),
        "bundle upgrades must not delete skill files"
    );
    assert!(skill_file(&tmp, "debug").exists());
    assert!(skill_file(&tmp, "docx").exists());
    assert!(skill_file(&tmp, "release").exists());
    // Feishu is optional — not auto-installed by the default pack.
    assert!(
        !skill_dir(&tmp, "feishu").exists(),
        "feishu must not be universally installed"
    );
    let ver = fs::read_to_string(marker_file(&tmp)).unwrap();
    assert_eq!(ver.trim(), BUNDLED_SKILL_VERSION);
}

#[test]
fn upgrade_preserves_modified_v4_best_practices() {
    let tmp = TempDir::new().unwrap();
    fs::create_dir_all(skill_dir(&tmp, "v4-best-practices")).unwrap();
    fs::write(
        skill_file(&tmp, "v4-best-practices"),
        "---\nname: v4-best-practices\ndescription: user-owned\n---\n\n# mine\n",
    )
    .unwrap();
    fs::write(marker_file(&tmp), "4").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(skill_dir(&tmp, "v4-best-practices").exists());
    let body = fs::read_to_string(skill_file(&tmp, "v4-best-practices")).unwrap();
    assert!(
        body.contains("user-owned"),
        "modified body must be preserved"
    );
}

#[test]
fn upgrade_preserves_user_modified_bundled_skill_body() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    let path = skill_file(&tmp, "debug");
    fs::write(
        &path,
        "---\nname: debug\ndescription: customized\n---\n\n# custom\n",
    )
    .unwrap();
    // Force version bump attempt
    fs::write(marker_file(&tmp), "4").unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    let body = fs::read_to_string(path).unwrap();
    assert!(
        body.contains("customized"),
        "user edit must not be overwritten by name alone"
    );
    assert_eq!(
        unrecognized_system_skills(tmp.path(), &Default::default()),
        vec!["debug"]
    );
}

#[test]
fn upgrade_from_superseded_hash_refreshes_untouched_and_preserves_edited() {
    let skill = BUNDLED_SKILLS
        .iter()
        .find(|skill| skill.name == "mcp-discovery")
        .unwrap();
    let policy = BundledSkillsConfig::default();
    let old = "---\nname: mcp-discovery\ndescription: superseded\n---\nold body\n";
    let hashes = format!("mcp-discovery {}\n", body_sha256(old));

    assert!(hash_is_listed(&hashes, "mcp-discovery", old));
    assert!(!hash_is_listed(
        &hashes,
        "mcp-discovery",
        &format!("{old}\n- my own house rule\n")
    ));
    assert!(!hash_is_listed(&hashes, "debug", old));

    let untouched = TempDir::new().unwrap();
    let path = skill_file(&untouched, "mcp-discovery");
    fs::create_dir_all(skill_dir(&untouched, "mcp-discovery")).unwrap();
    fs::write(&path, old).unwrap();
    let upgraded =
        install_one_with_hashes(untouched.path(), skill, Some("10"), &policy, &hashes).unwrap();
    assert!(upgraded);
    assert_eq!(fs::read_to_string(&path).unwrap(), MCP_DISCOVERY_BODY);

    let customized = TempDir::new().unwrap();
    let edited = format!("{old}\n- my own house rule\n");
    let edited_path = skill_file(&customized, "mcp-discovery");
    fs::create_dir_all(skill_dir(&customized, "mcp-discovery")).unwrap();
    fs::write(&edited_path, &edited).unwrap();
    let refreshed =
        install_one_with_hashes(customized.path(), skill, Some("10"), &policy, &hashes).unwrap();
    assert!(!refreshed);
    assert_eq!(fs::read_to_string(&edited_path).unwrap(), edited);

    let wrong_name = TempDir::new().unwrap();
    let other_hashes = format!("debug {}\n", body_sha256(old));
    let wrong_path = skill_file(&wrong_name, "mcp-discovery");
    fs::create_dir_all(skill_dir(&wrong_name, "mcp-discovery")).unwrap();
    fs::write(&wrong_path, old).unwrap();
    let refreshed_wrong =
        install_one_with_hashes(wrong_name.path(), skill, Some("10"), &policy, &other_hashes)
            .unwrap();
    assert!(!refreshed_wrong);
    assert_eq!(fs::read_to_string(&wrong_path).unwrap(), old);
}

#[test]
fn upgrade_preserves_an_intentionally_empty_mcp_discovery() {
    let tmp = TempDir::new().unwrap();
    let path = skill_file(&tmp, "mcp-discovery");
    fs::create_dir_all(skill_dir(&tmp, "mcp-discovery")).unwrap();
    fs::write(&path, "").unwrap();
    fs::write(marker_file(&tmp), "10").unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "");
}

#[test]
fn mcp_discovery_deleted_at_generation_10_stays_deleted() {
    let tmp = TempDir::new().unwrap();
    fs::write(marker_file(&tmp), "10").unwrap();

    install_system_skills(tmp.path(), &Default::default()).unwrap();

    assert!(
        !skill_file(&tmp, "mcp-discovery").exists(),
        "the digest allowance must not resurrect a skill the user removed"
    );
}

#[test]
fn end_user_pack_skills_parse_for_discovery() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    let registry = crate::SkillRegistry::discover(tmp.path());
    assert!(
        registry.warnings().is_empty(),
        "bundled skills should parse cleanly: {:?}",
        registry.warnings()
    );
    for name in [
        "debug", "test", "review", "document", "docx", "release", "plan", "verify",
    ] {
        assert!(registry.get(name).is_some(), "{name} must be discoverable");
    }
}

#[test]
fn procedural_skill_homes_remain_bundled_and_lazy() {
    for name in ["debug", "best-of-n", "simplify", "verify", "test", "review"] {
        assert!(
            is_bundled_skill_name(name),
            "procedural skill home must remain available on demand: {name}"
        );
    }
}

#[test]
fn shipped_body_hashes_cover_superseded_generations_and_reject_current_bodies() {
    for line in SHIPPED_BODY_HASHES.lines() {
        let (name, digest) = line.split_once(' ').expect("name and digest");
        assert!(
            is_bundled_skill_name(name) || retired_bundled_skill_name(name).is_some(),
            "{name} is neither bundled nor retired"
        );
        assert_eq!(digest.len(), 64, "{name}");
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()), "{name}");
    }
    for (name, digest) in [
        (
            "forget",
            "12ffaf4afc0aefb7a024d0b8dcf673fbf79cb5489a5872329e5eaf2b5cf0f5ad",
        ),
        (
            "gmail",
            "f6c242008c9b6c71c5e9ba4ea4fe3800268f9c9d443a6fb061d17418b5ee2b0e",
        ),
        (
            "google-calendar",
            "c05737fe2714eeda4f2f203c3066623d767489f354d9c9e4307a0d0a6967a3a0",
        ),
        (
            "help",
            "3e03eda8e9581682093eeb2c37fc18478b51ee2b014638f8927198e36ea613ef",
        ),
        (
            "mcp-discovery",
            "b7ecdccf9dc95ea82c562ea59f2fc940f2b43002b558185b89df4b07323d821b",
        ),
        (
            "pdf",
            "14d37e1c04d744f8994ead97771875f010b3c1d7eb00ecdd328f6c8fee70fdca",
        ),
        (
            "photos",
            "5f565864b2b42fadcb02e73647fdd086b36bd86e6705894b74b5ed17beafa5e5",
        ),
        (
            "plugin-creator",
            "8bc868fa92cf192a42fe150696df1b2248b7b2a8acc723b79937c81b10daac06",
        ),
        (
            "plugin-creator",
            "32139a0bdcf5da00cc0ce49144feb90540496023dd7121b8abc2f7db0debfe1b",
        ),
        (
            "plugin-creator",
            "e91aa6dfde62abd9548dda7a43bc097a82aa19385335117e86cb204edc9e294d",
        ),
        (
            "plugin-creator",
            "c761d6774b751a985ffed2894f595d8f871430b0a05a8e94bb7245399d811de7",
        ),
        (
            "plugin-creator",
            "2e71c88ea1d3c5838034185ad07ee7db8dc195c46136f2d25f816a6a4bd5a768",
        ),
        (
            "spotify",
            "5bf2d29160a4e650d0c4ffb77fdf6f5d0c4a6667d9068af713262e27f0719840",
        ),
    ] {
        let entry = format!("{name} {digest}");
        assert!(
            SHIPPED_BODY_HASHES.lines().any(|line| line == entry),
            "missing superseded digest entry: {entry}"
        );
    }
    for skill in BUNDLED_SKILLS {
        assert!(
            !is_superseded_shipped_body(skill.name, skill.body),
            "current body must not be listed as superseded: {}",
            skill.name
        );
    }
    assert!(MCP_DISCOVERY_BODY.contains("registry_sync {query:"));
    let plugin_creator = BUNDLED_SKILLS
        .iter()
        .find(|skill| skill.name == "plugin-creator")
        .unwrap();
    assert!(plugin_creator.body.contains("Create `plugin.json`"));
    assert!(plugin_creator.body.contains("cordis-plugin-development"));
    assert!(
        !plugin_creator
            .body
            .contains("never automate the trust token")
    );
}

#[test]
fn creator_skills_install_every_file_equal_to_the_pinned_bytes() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    let mut files = 0;
    for creator in CREATOR_SKILLS {
        let skill = BUNDLED_SKILLS
            .iter()
            .find(|skill| skill.name == creator.name)
            .unwrap();
        assert_eq!(
            fs::read_to_string(skill_file(&tmp, creator.name)).unwrap(),
            skill.body
        );
        for file in creator.files {
            assert_eq!(
                fs::read(skill_dir(&tmp, creator.name).join(file.path)).unwrap(),
                file.bytes,
                "{}/{}",
                creator.name,
                file.path
            );
            files += 1;
        }
    }
    assert_eq!(files + CREATOR_SKILLS.len(), 37);
    let license = include_bytes!("../../assets/dsh-creator/LICENSE");
    for name in CREATOR_SKILL_NAMES {
        let installed = fs::read(skill_dir(&tmp, name).join("LICENSE")).unwrap();
        assert_eq!(installed, license, "{name} must carry DeepSeek's licence");
        assert!(installed.starts_with(b"MIT License\n\nCopyright (c) 2026 DeepSeek\n"));
    }
    assert_eq!(CREATOR_SKILLS.len(), CREATOR_SKILL_NAMES.len());
    for name in CREATOR_SKILL_NAMES {
        assert!(is_bundled_skill_name(name));
    }
}

#[test]
fn an_edited_creator_skill_file_is_not_overwritten_on_upgrade() {
    let tmp = TempDir::new().unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    let edited = skill_dir(&tmp, "cordis-plugin-development").join("references/host-plugin.md");
    fs::write(&edited, "my notes").unwrap();
    let missing = skill_dir(&tmp, "cordis-plugin-development").join("templates/mcp/icon.svg");
    fs::remove_file(&missing).unwrap();
    fs::write(marker_file(&tmp), "20").unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    assert_eq!(fs::read_to_string(&edited).unwrap(), "my notes");
    assert!(missing.is_file());

    let body = skill_file(&tmp, "editing-cordis-compositions");
    fs::write(&body, "my own copy").unwrap();
    fs::write(marker_file(&tmp), "20").unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    assert_eq!(fs::read_to_string(body).unwrap(), "my own copy");
}
