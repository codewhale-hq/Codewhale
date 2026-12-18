use super::*;
use tempfile::TempDir;

fn write_flat(root: &Path, name: &str, body: &[u8]) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("SKILL.md");
    fs::write(&file, body).unwrap();
    file
}

#[test]
fn fresh_install_has_six_verified_bodies_and_one_fingerprint() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("skills");
    install_system_skills(&root, &Default::default()).unwrap();
    let pack = root.join(".system");
    assert_eq!(fs::read_dir(&pack).unwrap().count(), 7);
    for skill in BUNDLED_SKILLS {
        let entry = pack.join(skill.name).join("SKILL.md");
        assert_eq!(fs::read_to_string(&entry).unwrap(), skill.body);
        assert!(is_bundled_copy(&entry, skill.name, &root));
        assert!(!root.join(skill.name).exists());
    }
    let marker = pack.join(".fingerprint");
    let original = fs::read(&marker).unwrap();
    let time = fs::metadata(&marker).unwrap().modified().unwrap();
    assert_eq!(
        starter::installed_fingerprint(&root)
            .unwrap()
            .unwrap()
            .len(),
        64
    );
    install_system_skills(&root, &Default::default()).unwrap();
    assert_eq!(fs::read(&marker).unwrap(), original);
    assert_eq!(fs::metadata(marker).unwrap().modified().unwrap(), time);
}

#[test]
fn install_policy_controls_missing_files_without_replacing_personal_edits() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("skills");
    let mut policy = BundledSkillsConfig {
        install: Some(BundledSkillsInstall::None),
        ..Default::default()
    };
    install_system_skills(&root, &policy).unwrap();
    assert!(!root.exists());
    policy.install = Some(BundledSkillsInstall::Auto);
    policy.selected = Some(vec!["review".into(), "help".into()]);
    policy.disabled = Some(vec!["help".into()]);
    install_system_skills(&root, &policy).unwrap();
    let pack = root.join(".system");
    let review = pack.join("review/SKILL.md");
    assert!(review.exists());
    assert!(!pack.join("help").exists());
    fs::remove_file(&review).unwrap();
    policy.disabled = None;
    install_system_skills(&root, &policy).unwrap();
    assert!(pack.join("help/SKILL.md").exists());
    assert!(!review.exists());
    policy.install = Some(BundledSkillsInstall::All);
    install_system_skills(&root, &policy).unwrap();
    assert_eq!(fs::read_to_string(&review).unwrap(), REVIEW_BODY);
    fs::write(&review, b"personal edits").unwrap();
    install_system_skills(&root, &policy).unwrap();
    assert_eq!(fs::read(&review).unwrap(), b"personal edits");
}

#[test]
fn migration_requires_a_legacy_marker_and_an_unmodified_complete_tree() {
    for marker in [None, Some("0"), Some("26"), Some("future"), Some("28")] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        if let Some(value) = marker {
            fs::write(root.join(".system-installed-version"), value).unwrap();
        }
        let shipped = write_flat(root, "review", REVIEW_BODY.as_bytes());
        let edited = write_flat(root, "help", b"personal help");
        let manual = write_flat(root, "forget", FORGET_BODY.as_bytes());
        fs::write(root.join("forget/.installed-from"), "marketplace").unwrap();
        let extra = write_flat(root, "skill-creator", SKILL_CREATOR_BODY.as_bytes());
        fs::write(root.join("skill-creator/local.md"), "personal").unwrap();
        let binary = write_flat(root, "plugin-creator", &[0xff, 0xfe]);
        install_system_skills(root, &Default::default()).unwrap();
        assert_eq!(shipped.is_file(), marker != Some("26"));
        assert_eq!(fs::read(edited).unwrap(), b"personal help");
        assert_eq!(fs::read(binary).unwrap(), [0xff, 0xfe]);
        assert!(manual.is_file());
        assert!(extra.is_file());
        assert!(root.join(".system/review/SKILL.md").exists());
        assert_eq!(
            root.join(".system/skill-installer/SKILL.md").exists(),
            marker != Some("26")
        );
    }
}

#[test]
fn windows_upgrade_retires_only_the_exact_shipped_document_alias() {
    let shipped = include_str!("../../tests/fixtures/legacy-documents.md").replace('\n', "\r\n");
    for (body, retire) in [
        (shipped.clone(), true),
        (format!("{shipped}personal edit"), false),
    ] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        fs::write(root.join(".system-installed-version"), "8").unwrap();
        let entry = write_flat(root, "documents", body.as_bytes());
        install_system_skills(root, &Default::default()).unwrap();
        if retire {
            assert!(!entry.parent().unwrap().exists());
        } else {
            assert_eq!(fs::read(entry).unwrap(), body.as_bytes());
        }
    }
}

#[test]
fn migration_preserves_new_skills_and_intentional_removals_from_old_installs() {
    let tmp = TempDir::new().unwrap();
    fs::write(tmp.path().join(".system-installed-version"), "3").unwrap();
    install_system_skills(tmp.path(), &Default::default()).unwrap();
    let pack = tmp.path().join(".system");
    assert!(!pack.join("plugin-creator/SKILL.md").exists());
    assert!(pack.join("forget/SKILL.md").exists());
}

#[test]
fn interrupted_starter_replacement_recovers_a_selected_missing_body() {
    for file in ["SKILL.md", ".updating-SKILL"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let dir = root.join(".system/documents");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(file),
            include_str!("../../tests/fixtures/legacy-documents.md"),
        )
        .unwrap();
        let updated = BundledSkill {
            name: "documents",
            body: "Updated body",
            introduced_in: 5,
        };
        starter::seed(root, &updated, false).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("SKILL.md")).unwrap(),
            updated.body
        );
        assert!(!dir.join(".updating-SKILL").exists());
    }
}

#[test]
fn interrupted_upgrade_restores_edits_to_the_active_skill() {
    for edited in [b"personal guide".as_slice(), &[0xff]] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let dir = root.join(".system/review");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".updating-SKILL"), edited).unwrap();
        let skill = BUNDLED_SKILLS
            .iter()
            .find(|skill| skill.name == "review")
            .unwrap();
        starter::seed(root, skill, false).unwrap();
        assert_eq!(fs::read(dir.join("SKILL.md")).unwrap(), edited);
        assert!(!dir.join(".updating-SKILL").exists());
    }
}

#[test]
fn migration_preserves_copies_from_before_their_first_shipped_generation() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    fs::write(root.join(".system-installed-version"), "1").unwrap();
    let review = write_flat(root, "review", REVIEW_BODY.as_bytes());
    install_system_skills(root, &Default::default()).unwrap();
    assert_eq!(fs::read_to_string(review).unwrap(), REVIEW_BODY);
}

#[test]
fn migration_finishes_deleting_a_verified_partial_tree() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let id = uuid::Uuid::new_v4().to_string();
    let staging = root.join(format!(".system-retiring-{id}"));
    let partial = staging.join(".deleting-cordis-plugin-development");
    fs::create_dir_all(&partial).unwrap();
    fs::write(partial.join("LICENSE"), "remaining file").unwrap();
    fs::create_dir(root.join(".system")).unwrap();
    fs::write(root.join(".system/.retirement"), id).unwrap();
    fs::write(root.join(".system-installed-version"), "26").unwrap();
    install_system_skills(root, &Default::default()).unwrap();
    assert!(!staging.exists());
    assert!(!root.join("cordis-plugin-development").exists());
}

#[cfg(unix)]
#[test]
fn migration_preserves_hard_linked_flat_skills() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    fs::write(root.join(".system-installed-version"), "26").unwrap();
    let flat = write_flat(root, "review", REVIEW_BODY.as_bytes());
    fs::hard_link(&flat, root.join("my-review")).unwrap();
    install_system_skills(root, &Default::default()).unwrap();
    assert_eq!(fs::read_to_string(flat).unwrap(), REVIEW_BODY);
    assert!(starter::installed_fingerprint(root).unwrap().is_some());
}

#[test]
fn corrupt_fingerprint_does_not_reclassify_flat_user_skills() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let flat = write_flat(root, "review", REVIEW_BODY.as_bytes());
    fs::create_dir(root.join(".system")).unwrap();
    fs::write(root.join(".system/.fingerprint"), "broken").unwrap();
    fs::write(root.join(".system-installed-version"), "26").unwrap();
    install_system_skills(root, &Default::default()).unwrap();
    assert!(flat.is_file());
    assert!(starter::installed_fingerprint(root).unwrap().is_some());
}

#[cfg(unix)]
#[test]
fn migration_never_follows_a_linked_legacy_entry() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    let outside = TempDir::new().unwrap();
    let original = write_flat(outside.path(), "review", REVIEW_BODY.as_bytes());
    std::os::unix::fs::symlink(outside.path().join("review"), root.join("review")).unwrap();
    fs::write(root.join(".system-installed-version"), "26").unwrap();
    install_system_skills(root, &Default::default()).unwrap();
    assert_eq!(fs::read_to_string(original).unwrap(), REVIEW_BODY);
    assert!(
        fs::symlink_metadata(root.join("review"))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn contributor_onboarding_is_repo_local_and_keeps_its_refusals() {
    assert!(
        !is_bundled_skill_name("contributor-onboarding"),
        "contributor-onboarding must not ship to every user anymore"
    );

    let body = include_str!("../../../../docs/skills/contributor-onboarding/SKILL.md");
    assert!(body.contains("invocation: explicit-only"));
    assert!(body.contains("Do not run `git fetch`, `git pull`, `git rebase`"));
    assert!(body.contains("Do not stash, discard, reset, or commit a dirty tree"));
    assert!(body.contains("cargo clippy --workspace --all-targets --all-features --locked"));
    assert!(body.contains(".github/workflows/ci.yml"));
    assert!(body.contains("Do not call a model provider"));
    assert!(body.contains("./target/release/codewhale exec --help"));
    assert!(body.contains("Never select a provider for them"));
    assert!(body.contains("@JayBeest"));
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
            "fleet-manager",
            "fa4369c7192553e986bb68644c7163a60e39fc6e530d4746d43830f2d369930a",
        ),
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
