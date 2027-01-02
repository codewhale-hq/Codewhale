use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::agent_plugin::resolve_manifest_path;
use crate::discovery::{DiscoveryConfig, discover_with_config};
use crate::manifest::PluginManifest;
use crate::types::LoadedPlugin;

const CHECKOUT_VARIABLE: &str = "CODEWHALE_PLUGIN_CATALOG";

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn package_folders(checkout: &Path) -> Vec<PathBuf> {
    let mut folders = ["plugins", "external_plugins"]
        .iter()
        .filter_map(|parent| fs::read_dir(checkout.join(parent)).ok())
        .flatten()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    folders.sort();
    folders
}

fn listed_folders(checkout: &Path) -> BTreeSet<PathBuf> {
    let text = fs::read_to_string(checkout.join(".claude-plugin/marketplace.json")).unwrap();
    let catalog: serde_json::Value = serde_json::from_str(&text).unwrap();
    catalog["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|plugin| plugin["source"].as_str())
        .map(|source| checkout.join(source.trim_start_matches("./")))
        .collect()
}

fn turned_on(package: &Path) -> Result<LoadedPlugin, String> {
    let tmp = tempfile::tempdir().unwrap();
    let config = DiscoveryConfig {
        workspace: tmp.path().join("project"),
        user_plugins_dir: tmp.path().join("plugins"),
        workspace_plugins_dir: tmp.path().join("workspace-plugins"),
        builtin_plugin_dirs: Vec::new(),
        state_path: tmp.path().join("state/state.json"),
    };
    copy_folder(package, &config.user_plugins_dir.join("package"));
    let mut registry = discover_with_config(&config);
    let name = registry
        .list()
        .first()
        .map(|plugin| plugin.name().to_string())
        .ok_or("it is not discovered")?;
    registry.trust(&name)?;
    registry.enable(&name)?;
    let registry = discover_with_config(&config);
    let plugin = registry.get(&name).ok_or("it is gone after trust")?;
    if plugin.active() {
        Ok(plugin.clone())
    } else {
        Err(format!(
            "{}: {:?}",
            plugin.state_label(),
            plugin.diagnostics
        ))
    }
}

fn describe(plugin: &LoadedPlugin) -> String {
    let inventory = &plugin.inventory;
    format!(
        "skills={} commands={} agents={} connectors={} hooks={}",
        plugin.skill_snapshots.len(),
        inventory.commands,
        inventory.agents,
        inventory.mcp_servers,
        inventory.hooks
    )
}

#[test]
#[ignore = "reads the plugin checkout named by CODEWHALE_PLUGIN_CATALOG"]
fn import_every_plugin_in_a_checkout() {
    let checkout = std::env::var_os(CHECKOUT_VARIABLE)
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("set {CHECKOUT_VARIABLE} to a plugin checkout"));
    let listed = listed_folders(&checkout);
    let mut totals = [[0usize; 3]; 2];
    let mut stuck = Vec::new();
    for package in package_folders(&checkout) {
        let label = package
            .strip_prefix(&checkout)
            .unwrap()
            .display()
            .to_string();
        let read = resolve_manifest_path(&package)
            .ok_or_else(|| "it has no manifest".to_string())
            .and_then(|manifest| PluginManifest::validate_from_path(&manifest))
            .map(|_| turned_on(&package));
        let column = match read {
            Err(reason) => {
                println!("refused\t{label}\n\t{reason}");
                2
            }
            Ok(Err(reason)) => {
                println!("stuck\t{label}\n\t{reason}");
                stuck.push(label);
                2
            }
            Ok(Ok(plugin)) => {
                let is_partial = plugin.left_out_parts().next().is_some();
                let word = if is_partial { "partial" } else { "installed" };
                println!("{word}\t{label}\t{}", describe(&plugin));
                for hook in &plugin.reviewed_hooks {
                    println!("\thook {hook}");
                }
                for note in &plugin.import_notes {
                    println!("\t{}", note.message());
                }
                usize::from(is_partial)
            }
        };
        totals[usize::from(!listed.contains(&package))][column] += 1;
    }
    for (group, [installed, partial, refused]) in
        ["in the catalog", "not in the catalog"].iter().zip(totals)
    {
        println!("{group}: installed={installed} partial={partial} refused={refused}");
    }
    assert!(
        stuck.is_empty(),
        "these import but cannot be turned on: {stuck:#?}"
    );
}
