use super::{DEFAULT_MAX_SIZE_BYTES, INSTALLED_FROM_MARKER, tarball};
use crate::PluginDiscoveryContext;
use crate::agent_plugin::{
    PLUGIN_JSON_NAME, PLUGIN_SCHEMA_URL, is_standard_plugin_name, resolve_manifest_path,
};
use crate::discovery::DiscoveryConfig;
use crate::manifest::{PluginManifest, ValidatedManifest};
use crate::types::{LoadedPlugin, PluginDiagnosticLevel};
use anyhow::{Context, Result, ensure};
use codewhale_runtime::hashing::{hex_bytes, sha256_hex};
use codewhale_util::{bundle_file::open_bundle_file, path_identity::metadata_is_link_or_reparse};
use flate2::{Compression, write::GzEncoder};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const CASES: &str = "plugin.eval.json";
const MAX_CASE_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
pub enum Operation {
    Init,
    Validate,
    Test,
    Eval,
    Pack { output: Option<PathBuf> },
    PublishPreview,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    version: u32,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    skill: String,
    contains: Vec<String>,
    #[serde(default)]
    excludes: Vec<String>,
}

pub fn run(directory: &Path, operation: Operation) -> Result<Value> {
    if matches!(operation, Operation::Init) {
        scaffold(directory)?;
    }
    let manifest =
        resolve_manifest_path(directory).context("No plugin manifest in this directory")?;
    let source = PluginManifest::validate_from_path(&manifest).map_err(anyhow::Error::msg)?;
    let meta = &source.manifest.plugin;
    let mut report = json!({
        "name": meta.name, "version": meta.version, "content_hash": source.content_hash,
        "capability_hash": source.capability_hash, "inventory": source.inventory,
        "compatibility": source.inventory.compatibility(), "applicable": source.applicable,
        "file_count": source.file_hashes.len(), "warning_count": source.warnings.len(),
    });
    if matches!(operation, Operation::Init | Operation::Validate) {
        return Ok(report);
    }
    let bytes = archive(&source)?;
    let (skills, tests) = round_trip(&source, &bytes, matches!(operation, Operation::Eval))?;
    report["archive_verified"] = json!(true);
    report["skills_loaded"] = json!(skills);
    report["evaluations_passed"] = json!(tests);
    report["sha256"] = json!(sha256_hex(&bytes));
    report["archive_bytes"] = json!(bytes.len());
    if matches!(
        operation,
        Operation::Pack { .. } | Operation::PublishPreview
    ) {
        ensure!(
            is_standard_plugin_name(&meta.name),
            "Use a standard plugin name before packing"
        );
        semver::Version::parse(&meta.version).context("Use a semantic version before packing")?;
        report["files"] = json!(source.file_hashes.keys().collect::<Vec<_>>());
    }
    match operation {
        Operation::Pack { output } => {
            let output = output.unwrap_or_else(|| {
                source
                    .canonical_root
                    .with_file_name(format!("{}-{}.tar.gz", meta.name, meta.version))
            });
            let path = write_archive(&source.canonical_root, &output, &bytes)?;
            report["archive"] = json!(path);
        }
        Operation::PublishPreview => {
            report["dry_run"] = json!(true);
            report["published"] = json!(false);
        }
        _ => {}
    }
    Ok(report)
}

fn scaffold(directory: &Path) -> Result<()> {
    let name = directory
        .file_name()
        .and_then(|name| name.to_str())
        .context("Choose a new plugin folder")?;
    ensure!(
        is_standard_plugin_name(name),
        "Use a lowercase plugin name with digits, single hyphens or periods"
    );
    fs::create_dir(directory)
        .context("Create a new plugin folder without replacing existing files")?;
    let write = |file: &str, data: &str| -> Result<()> {
        let mut out = fs::File::create_new(directory.join(file))?;
        out.write_all(data.as_bytes())?;
        Ok(())
    };
    let manifest = json!({
        "$schema": PLUGIN_SCHEMA_URL, "name": name,
        "version": "0.1.0", "description": "Summarize the changes in a working tree."
    });
    write(PLUGIN_JSON_NAME, &serde_json::to_string_pretty(&manifest)?)?;
    fs::create_dir(directory.join("skills"))?;
    fs::create_dir(directory.join("skills/brief"))?;
    write(
        "skills/brief/SKILL.md",
        "---\nname: brief\ndescription: Summarize changes and checks for a handoff.\n---\nRead the current diff. Summarize the changes, name the affected files and list any tests you ran. Leave the working tree unchanged.\n",
    )?;
    let cases = json!({"version": 1, "cases": [
        {"skill": "brief", "contains": ["affected files", "tests you ran"], "excludes": ["git push"]}
    ]});
    write(CASES, &serde_json::to_string_pretty(&cases)?)
}

fn archive(source: &ValidatedManifest) -> Result<Vec<u8>> {
    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(encoder);
    let mut remaining = DEFAULT_MAX_SIZE_BYTES;
    for (path, expected) in &source.file_hashes {
        for component in path.components() {
            let name = component
                .as_os_str()
                .to_str()
                .context("Plugin paths must be UTF-8")?;
            let folded = name.to_ascii_lowercase();
            ensure!(
                !matches!(
                    folded.as_str(),
                    ".git" | ".env" | ".npmrc" | ".netrc" | ".ssh" | ".aws" | INSTALLED_FROM_MARKER
                ) && !folded.starts_with(".env.")
                    && !folded.ends_with(".pem")
                    && !folded.ends_with(".key")
                    && !name.contains(['\\', ':'])
                    && !name.chars().any(char::is_control),
                "Remove private files and nonportable names before packing"
            );
        }
        let file = codewhale_util::fs_confined::open_read(
            &source.canonical_root,
            &source.canonical_root.join(path),
        )?;
        let metadata = file.metadata()?;
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::MetadataExt;
            ensure!(metadata.nlink() == 1, "A plugin file has another hard link");
            metadata.mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        let mut bytes = Vec::new();
        file.take(remaining + 1).read_to_end(&mut bytes)?;
        let size = bytes.len() as u64;
        ensure!(
            size <= remaining && size == metadata.len(),
            "Plugin size changed during packing"
        );
        remaining -= size;
        let digest = Sha256::new()
            .chain_update(b"codewhale-plugin-file-bytes-v1\0")
            .chain_update(&bytes)
            .finalize();
        ensure!(
            hex_bytes(digest) == *expected,
            "A plugin file changed during packing"
        );
        let mut header = tar::Header::new_gnu();
        header.set_size(size);
        header.set_mode(if executable { 0o755 } else { 0o644 });
        header.set_cksum();
        tar.append_data(
            &mut header,
            Path::new("package").join(path),
            bytes.as_slice(),
        )?;
    }
    Ok(tar.into_inner()?.finish()?)
}

fn round_trip(source: &ValidatedManifest, bytes: &[u8], eval: bool) -> Result<(usize, usize)> {
    let scan = tarball::scan_tarball_for_bundle(bytes, DEFAULT_MAX_SIZE_BYTES, None)?;
    ensure!(
        !scan.is_dsh,
        "Convert the Harness package to a Codewhale bundle before packing"
    );
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    let config = DiscoveryConfig {
        workspace: root.join("workspace"),
        user_plugins_dir: root.join("plugins"),
        workspace_plugins_dir: root.join("unused"),
        builtin_plugin_dirs: Vec::new(),
        state_path: root.join("state/plugins.json"),
    };
    let staged = config.user_plugins_dir.join("candidate");
    fs::create_dir_all(&staged)?;
    tarball::extract_into(&scan, bytes, &staged, DEFAULT_MAX_SIZE_BYTES)?;
    let context = PluginDiscoveryContext::isolated_for_author(&config);
    let registry = context.registry_for_workspace(&config.workspace);
    let plugin = registry
        .get(&source.manifest.plugin.name)
        .context("The Engine could not discover the unpacked plugin")?;
    ensure!(
        !plugin.enabled && !plugin.trusted(),
        "Expected a new untrusted plugin"
    );
    ensure!(
        plugin.content_hash == source.content_hash
            && plugin.capability_hash == source.capability_hash,
        "Unpacked content differs from the source. Check for empty directories or concurrent edits"
    );
    if let Some(issue) = plugin
        .diagnostics
        .iter()
        .find(|item| item.level == PluginDiagnosticLevel::Error)
    {
        anyhow::bail!("Plugin failed the Engine check ({})", issue.code);
    }
    ensure!(
        source.components.skills.is_empty() || !plugin.skill_snapshots.is_empty(),
        "No skill loaded from the declared roots"
    );
    let cases = evaluate(&staged, plugin, eval)?;
    Ok((plugin.skill_snapshots.len(), cases))
}

fn evaluate(staged: &Path, plugin: &LoadedPlugin, required: bool) -> Result<usize> {
    let cases = staged.join(CASES);
    if !cases.try_exists()? {
        ensure!(
            !required,
            "Add plugin.eval.json with at least one skill case"
        );
        return Ok(0);
    }
    let mut bytes = Vec::new();
    open_bundle_file(&cases)?
        .take(MAX_CASE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_CASE_BYTES,
        "Evaluation file exceeds 1 MiB"
    );
    let suite: Suite = serde_json::from_slice(&bytes).context("Invalid plugin.eval.json")?;
    ensure!(
        suite.version == 1 && (1..=1000).contains(&suite.cases.len()),
        "Expected 1 to 1000 version 1 skill cases"
    );
    for (index, case) in suite.cases.iter().enumerate() {
        let number = index + 1;
        let mut matching = plugin
            .skill_snapshots
            .iter()
            .filter(|skill| skill.name == case.skill);
        let skill = matching
            .next()
            .with_context(|| format!("Case {number} names an unknown skill"))?;
        ensure!(
            matching.next().is_none(),
            "Case {number} names more than one skill"
        );
        ensure!(
            !case.contains.is_empty()
                && case
                    .contains
                    .iter()
                    .all(|text| !text.is_empty() && skill.body.contains(text.as_str()))
                && case
                    .excludes
                    .iter()
                    .all(|text| !skill.body.contains(text.as_str())),
            "Skill text did not pass case {number}"
        );
    }
    Ok(suite.cases.len())
}

fn write_archive(root: &Path, target: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let parent = target
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let metadata = fs::symlink_metadata(parent)?;
    ensure!(
        !metadata_is_link_or_reparse(&metadata),
        "Use a real folder for the archive"
    );
    let parent = fs::canonicalize(parent)?;
    ensure!(
        !parent.starts_with(root),
        "Write the archive outside the plugin"
    );
    let output = parent.join(target.file_name().context("Choose an archive filename")?);
    let mut file = tempfile::NamedTempFile::new_in(&parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(&output)
        .context("Choose a new archive filename")?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("changes");
        let report = run(&directory, Operation::Init).unwrap();
        assert_eq!(report["name"], "changes");
        assert_eq!(report["file_count"], 3);
        (root, directory)
    }

    #[test]
    fn scaffold_load_pack_and_preview_share_the_installer_and_digest() {
        let (root, directory) = sample();
        let validation = run(&directory, Operation::Validate).unwrap();
        let test = run(&directory, Operation::Test).unwrap();
        assert_eq!(test["skills_loaded"], 1);
        assert_eq!(test["evaluations_passed"], 1);
        assert_eq!(test["archive_verified"], true);
        assert_eq!(test["content_hash"], validation["content_hash"]);
        let preview = run(&directory, Operation::PublishPreview).unwrap();
        assert_eq!(preview["published"], false);
        assert_eq!(preview["dry_run"], true);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        let pack = run(&directory, Operation::Pack { output: None }).unwrap();
        let archive = root.path().join("changes-0.1.0.tar.gz");
        let bytes = fs::read(&archive).unwrap();
        assert_eq!(pack["sha256"], sha256_hex(&bytes));
        assert_eq!(pack["sha256"], preview["sha256"]);
        assert_eq!(pack["sha256"], test["sha256"]);
        let staged = tarball::stage_tarball(
            &bytes,
            &root.path().join("installed"),
            DEFAULT_MAX_SIZE_BYTES,
            None,
        )
        .unwrap();
        assert_eq!(staged.name, "changes");
        assert_eq!(staged.content_hash, validation["content_hash"]);
        assert!(!directory.join(INSTALLED_FROM_MARKER).exists());
    }

    #[test]
    fn existing_files_and_output_inside_the_plugin_are_preserved() {
        let (root, directory) = sample();
        let target = root.path().join("existing.tar.gz");
        fs::write(&target, b"existing").unwrap();
        assert!(run(&directory, Operation::Init).is_err());
        assert!(
            run(
                &directory,
                Operation::Pack {
                    output: Some(target.clone())
                }
            )
            .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        let nested = directory.join("copy.tar.gz");
        assert!(
            run(
                &directory,
                Operation::Pack {
                    output: Some(nested.clone())
                }
            )
            .is_err()
        );
        assert!(!nested.exists());
        for name in ["Bad Name", ".directory", "a--b"] {
            assert!(run(&root.path().join(name), Operation::Init).is_err());
        }
    }

    #[test]
    fn a_failed_skill_case_prevents_packing_and_watchers_see_repairs() {
        let (root, directory) = sample();
        let initial = run(&directory, Operation::Eval).unwrap();
        let skill = directory.join("skills/brief/SKILL.md");
        let text = fs::read_to_string(&skill).unwrap();
        fs::write(&skill, text.replace("tests you ran", "coverage")).unwrap();
        assert!(
            run(&directory, Operation::Eval)
                .unwrap_err()
                .to_string()
                .contains("case 1")
        );
        assert!(run(&directory, Operation::Pack { output: None }).is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        fs::write(&skill, format!("{text}\nRecord dates.\n")).unwrap();
        let current = run(&directory, Operation::Test).unwrap();
        assert_ne!(current["content_hash"], initial["content_hash"]);
        assert_ne!(current["sha256"], initial["sha256"]);
        fs::remove_file(directory.join(CASES)).unwrap();
        assert!(run(&directory, Operation::Eval).is_err());
        assert_eq!(
            run(&directory, Operation::Test).unwrap()["evaluations_passed"],
            0
        );
    }

    #[test]
    fn changed_or_private_files_never_enter_the_archive() {
        let (_root, directory) = sample();
        let verified =
            PluginManifest::validate_from_path(&directory.join(PLUGIN_JSON_NAME)).unwrap();
        fs::write(directory.join(CASES), "{}").unwrap();
        assert!(archive(&verified).is_err());
        for file in [
            ".env",
            ".npmrc",
            "signing.key",
            "cert.pem",
            INSTALLED_FROM_MARKER,
        ] {
            fs::write(directory.join(file), "fixture").unwrap();
            let verified =
                PluginManifest::validate_from_path(&directory.join(PLUGIN_JSON_NAME)).unwrap();
            assert!(archive(&verified).is_err());
            fs::remove_file(directory.join(file)).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_refused() {
        let (root, directory) = sample();
        let external = root.path().join("other.txt");
        fs::write(&external, "outside").unwrap();
        let linked = directory.join("extra.txt");
        std::os::unix::fs::symlink(&external, &linked).unwrap();
        assert!(run(&directory, Operation::Test).is_err());
        fs::remove_file(&linked).unwrap();
        fs::hard_link(&external, &linked).unwrap();
        assert!(run(&directory, Operation::Test).is_err());
    }
}
