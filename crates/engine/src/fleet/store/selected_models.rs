use std::path::Path;

use anyhow::{Result, ensure};
use codewhale_runtime::config::Config;
use serde::{Deserialize, Serialize};

use super::{
    FleetFile, FleetMember, FleetScope, MAX_ROUTE_FIELD_CHARS, SELECTED_FILE, SelectedFleet,
    ensure_fleets_dir, member_pins, read_selection_result, read_store_file, resolve_selected_fleet,
    save_fleet_body, slugify, with_fleet_write_lock, workspace_fleet_files_allowed,
    workspace_fleets_dir,
};
use crate::fleet::members::{models_of, unique_member_id};
use crate::model_inventory::{RouteSelection, exact_route_inventory};
use crate::provider_readiness::ProviderReadinessSnapshot;

#[derive(Debug, Serialize)]
pub struct View {
    pub name: String,
    pub scope: FleetScope,
    pub revision: String,
    pub models: Vec<Model>,
}

#[derive(Debug, Serialize)]
pub struct Model {
    pub provider: String,
    pub model: String,
    pub operator: bool,
    pub roles: Vec<String>,
    pub shortlist: bool,
    pub removable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Add {
        expected_revision: String,
        provider: String,
        model: String,
        selection: RouteSelection,
    },
    Remove {
        expected_revision: String,
        provider: String,
        model: String,
    },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChangeError {
    #[error("Select a Fleet before changing models")]
    NoSelection,
    #[error("The selected Fleet changed. Reload before applying")]
    Revision,
    #[error("The provider binding changed. Refresh the provider before applying")]
    Binding,
    #[error("Refresh the model list and choose a current chat model with tool support")]
    Inventory,
    #[error("The operator or a saved member pins this model")]
    Protected,
    #[error("Choose an exact provider and model for this Fleet")]
    Invalid,
}

struct Snapshot {
    selected: SelectedFleet,
    fleet: FleetFile,
    view: View,
}

fn snapshot(workspace: &Path) -> Result<Option<Snapshot>> {
    let Some(selected) = resolve_selected_fleet(workspace)? else {
        return Ok(None);
    };
    let source = read_store_file(&selected.path)?;
    let fleet = FleetFile::parse(&source)?;
    ensure!(
        fleet.file_slug() == slugify(&selected.name),
        ChangeError::Revision
    );
    let folder_choice = workspace_fleet_files_allowed(workspace)
        && read_selection_result(&workspace_fleets_dir(workspace))?.is_some();
    let mut bytes = serde_json::to_vec(&(
        workspace.as_os_str().as_encoded_bytes(),
        selected.path.as_os_str().as_encoded_bytes(),
        selected.scope,
        &selected.name,
        folder_choice,
    ))?;
    bytes.extend_from_slice(source.as_bytes());
    let models = models_of(&fleet)
        .into_iter()
        .map(|route| {
            let operator = fleet
                .operator
                .as_ref()
                .is_some_and(|op| route.matches(&op.provider, &op.model));
            let shortlist = fleet
                .members
                .iter()
                .any(|m| m.shortlist && member_pins(m, &route.provider, &route.model));
            Model {
                removable: shortlist && !operator && route.roles.is_empty(),
                provider: route.provider,
                model: route.model,
                operator,
                roles: route.roles,
                shortlist,
            }
        })
        .collect();
    let view = View {
        name: fleet.name.clone(),
        scope: selected.scope,
        revision: codewhale_runtime::hashing::sha256_hex(&bytes),
        models,
    };
    Ok(Some(Snapshot {
        selected,
        fleet,
        view,
    }))
}

pub fn read(workspace: &Path) -> Result<Option<View>> {
    Ok(snapshot(workspace)?.map(|snapshot| snapshot.view))
}

pub fn update(
    workspace: &Path,
    config: &Config,
    health: &ProviderReadinessSnapshot,
    change: Change,
) -> Result<View> {
    let selected = resolve_selected_fleet(workspace)?.ok_or(ChangeError::NoSelection)?;
    let (root, _) = ensure_fleets_dir(selected.scope, workspace)?;
    let folder = workspace_fleets_dir(workspace);
    let folder_override = selected.scope == FleetScope::Personal
        && workspace_fleet_files_allowed(workspace)
        && read_selection_result(&folder)?.is_some();
    let apply = || -> Result<View> {
        if selected.scope == FleetScope::Personal {
            ensure!(
                folder_override
                    == (workspace_fleet_files_allowed(workspace)
                        && read_selection_result(&folder)?.is_some()),
                ChangeError::Revision
            );
        }
        let Snapshot {
            selected: current,
            mut fleet,
            view,
        } = snapshot(workspace)?.ok_or(ChangeError::Revision)?;
        let (expected, provider, model, add) = match change {
            Change::Add {
                expected_revision,
                provider,
                model,
                selection,
            } => (expected_revision, provider, model, Some(selection)),
            Change::Remove {
                expected_revision,
                provider,
                model,
            } => (expected_revision, provider, model, None),
        };
        ensure!(
            current == selected && view.revision == expected,
            ChangeError::Revision
        );
        for field in [&provider, &model] {
            ensure!(
                !field.is_empty()
                    && field.trim() == field
                    && field.chars().count() <= MAX_ROUTE_FIELD_CHARS
                    && !field.chars().any(char::is_control),
                ChangeError::Invalid
            );
        }
        let existing = view
            .models
            .iter()
            .find(|row| super::provider_ids_match(&row.provider, &provider) && row.model == model);
        if let Some(selection) = add {
            let identity = config
                .resolve_provider_pin_identity(&provider)
                .map_err(|_| ChangeError::Binding)?;
            ensure!(
                super::provider_ids_match(identity.key.as_str(), &provider),
                ChangeError::Binding
            );
            ensure!(
                codewhale_runtime::catalog_cache::valid_catalog_model_id(&model),
                ChangeError::Invalid
            );
            let inventory = exact_route_inventory(config, &identity, health, &[])
                .map_err(|_| ChangeError::Inventory)?;
            ensure!(
                inventory.binding_id == selection.binding_id,
                ChangeError::Binding
            );
            ensure!(
                inventory.models.iter().any(|row| row.selection == selection
                    && row.model == model
                    && crate::worker_model_pool::eligible(row, &inventory, false))
                    && inventory.is_current(config, &identity),
                ChangeError::Inventory
            );
            if existing.is_some() {
                return Ok(view);
            }
            let mut base = slugify(&model);
            base.truncate(28);
            let id = unique_member_id(&fleet, &base, &base);
            fleet.members.push(FleetMember {
                id,
                display_name: None,
                shortlist: true,
                role: String::new(),
                model: Some(model),
                provider: Some(provider),
                reasoning: None,
                instructions: None,
                requires: Vec::new(),
            });
        } else {
            ensure!(
                existing.ok_or(ChangeError::Invalid)?.removable,
                ChangeError::Protected
            );
            fleet
                .members
                .retain(|member| !member.shortlist || !member_pins(member, &provider, &model));
        }
        ensure!(
            snapshot(workspace)?.is_some_and(|latest| latest.view.revision == expected),
            ChangeError::Revision
        );
        save_fleet_body(&fleet, selected.scope, &root, &selected.path)?;
        let saved = snapshot(workspace)?.ok_or(ChangeError::Revision)?;
        ensure!(saved.selected == selected, ChangeError::Revision);
        Ok(saved.view)
    };
    if folder_override {
        let (folder_root, _) = ensure_fleets_dir(FleetScope::Workspace, workspace)?;
        return with_fleet_write_lock(
            &folder_root,
            &folder.join(SELECTED_FILE),
            Some(&root),
            apply,
        );
    }
    with_fleet_write_lock(&root, &selected.path, None, apply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::store::{FleetOperator, save_fleet, set_selected};
    use serde_json::json;

    fn fixture() -> FleetFile {
        let mut fleet = FleetFile::new("Team".into(), None).unwrap();
        fleet.operator = Some(FleetOperator {
            provider: "first".into(),
            model: "same".into(),
            reasoning: None,
        });
        fleet.members = serde_json::from_value(json!([
            {"id":"reviewer","provider":"second","model":"same","role":"review","instructions":"private"},
            {"id":"also-listed","provider":"second","model":"same","shortlist":true},
            {"id":"retired","provider":"third","model":"same","shortlist":true},
            {"id":"alternate","provider":"third","model":"Same","shortlist":true}
        ])).unwrap();
        fleet
    }

    fn remove(view: &View, provider: &str, model: &str) -> Change {
        serde_json::from_value(json!({"action":"remove","expected_revision":view.revision,"provider":provider,"model":model})).unwrap()
    }

    fn apply(ws: &Path, change: Change) -> Result<View> {
        update(
            ws,
            &Config::default(),
            &ProviderReadinessSnapshot::default(),
            change,
        )
    }

    #[test]
    fn reads_are_pure_and_removals_respect_roles_operator_and_exact_ids() {
        let _home = crate::test_support::SealedHome::new();
        let ws = tempfile::tempdir().unwrap();
        let ws = ws.path();
        assert!(read(ws).unwrap().is_none());
        assert!(!workspace_fleets_dir(ws).exists());
        let fleet = fixture();
        let path = save_fleet(&fleet, FleetScope::Personal, ws).unwrap();
        set_selected(&fleet.name, FleetScope::Personal, ws).unwrap();
        let before = std::fs::read(&path).unwrap();
        let view = read(ws).unwrap().unwrap();
        assert_eq!(view.models.len(), 4);
        assert!(view.models[0].operator);
        assert_eq!(view.models[1].roles, ["review"]);
        assert!(view.models[1].shortlist && !view.models[1].removable);
        assert!(!serde_json::to_string(&view).unwrap().contains("private"));
        for provider in ["first", "second"] {
            assert_eq!(
                apply(ws, remove(&view, provider, "same"))
                    .unwrap_err()
                    .downcast_ref::<ChangeError>(),
                Some(&ChangeError::Protected)
            );
        }
        assert_eq!(before, std::fs::read(&path).unwrap());
        let new = apply(ws, remove(&view, "third", "same")).unwrap();
        assert_ne!(new.revision, view.revision);
        assert_eq!(new.models.len(), 3);
        assert_eq!(new.models[2].model, "Same");
        let stored = FleetFile::parse(&read_store_file(&path).unwrap()).unwrap();
        assert_eq!(stored.members[0], fleet.members[0]);
        assert_eq!(stored.operator, fleet.operator);
        assert_eq!(read(ws).unwrap().unwrap().revision, new.revision);
    }

    #[test]
    fn revision_covers_exact_source_and_selection_even_with_identical_files() {
        let _home = crate::test_support::SealedHome::new();
        let ws = tempfile::tempdir().unwrap();
        let ws = ws.path();
        crate::test_support::trust_workspace(ws);
        let fleet = fixture();
        let personal = save_fleet(&fleet, FleetScope::Personal, ws).unwrap();
        set_selected(&fleet.name, FleetScope::Personal, ws).unwrap();
        let view = read(ws).unwrap().unwrap();
        let original = read_store_file(&personal).unwrap();
        std::fs::write(&personal, format!("{original}\n")).unwrap();
        let stale = || {
            assert_eq!(
                apply(ws, remove(&view, "third", "same"))
                    .unwrap_err()
                    .downcast_ref::<ChangeError>(),
                Some(&ChangeError::Revision)
            )
        };
        stale();
        std::fs::write(&personal, &original).unwrap();
        set_selected(&fleet.name, FleetScope::Workspace, ws).unwrap();
        stale();
        let scoped = save_fleet(&fleet, FleetScope::Workspace, ws).unwrap();
        stale();
        assert_eq!(read_store_file(&personal).unwrap(), original);
        assert_eq!(read_store_file(&scoped).unwrap(), original);
    }

    #[test]
    fn first_folder_selection_and_personal_edits_share_the_personal_lock() {
        use crate::fleet::store::{
            open_fleet_lock, personal_fleets_dir, with_selection_write_lock,
        };
        let _home = crate::test_support::SealedHome::new();
        let ws = tempfile::tempdir().unwrap();
        let ws = ws.path();
        crate::test_support::trust_workspace(ws);
        let fleet = fixture();
        save_fleet(&fleet, FleetScope::Personal, ws).unwrap();
        set_selected(&fleet.name, FleetScope::Personal, ws).unwrap();
        let original = read(ws).unwrap().unwrap();
        let current = apply(ws, remove(&original, "third", "same")).unwrap();
        assert!(!workspace_fleets_dir(ws).exists());

        let personal = personal_fleets_dir().unwrap();
        let (root, folder) = ensure_fleets_dir(FleetScope::Workspace, ws).unwrap();
        let selected = folder.join(SELECTED_FILE);
        assert!(!selected.exists());
        let mut contender = fd_lock::RwLock::new(
            open_fleet_lock(&personal, &personal.join(SELECTED_FILE)).unwrap(),
        );
        with_selection_write_lock(FleetScope::Workspace,&root,&selected,||{
            assert!(matches!(contender.try_write(),Err(error) if error.kind()==std::io::ErrorKind::WouldBlock));
            Ok(())
        }).unwrap();
        assert!(contender.try_write().is_ok());
        set_selected(&fleet.name, FleetScope::Workspace, ws).unwrap();
        assert_eq!(
            apply(ws, remove(&current, "third", "Same"))
                .unwrap_err()
                .downcast_ref::<ChangeError>(),
            Some(&ChangeError::Revision)
        );
        assert_eq!(
            read(ws).unwrap().unwrap().models.len(),
            current.models.len()
        );
    }

    #[test]
    fn folder_and_personal_locks_can_reference_the_same_directory() {
        use crate::fleet::store::{personal_fleets_dir, with_selection_write_lock};
        let _home = crate::test_support::SealedHome::new();
        let personal = personal_fleets_dir().unwrap();
        std::fs::create_dir_all(&personal).unwrap();
        with_selection_write_lock(
            FleetScope::Workspace,
            &personal,
            &personal.join(SELECTED_FILE),
            || Ok(()),
        )
        .unwrap();
    }

    #[test]
    fn competing_changes_with_one_revision_have_one_winner() {
        let ws = tempfile::tempdir().unwrap();
        let ws = ws.path();
        crate::test_support::trust_workspace(ws);
        let fleet = fixture();
        save_fleet(&fleet, FleetScope::Workspace, ws).unwrap();
        set_selected(&fleet.name, FleetScope::Workspace, ws).unwrap();
        let view = read(ws).unwrap().unwrap();
        let barrier = std::sync::Barrier::new(2);
        let results = std::thread::scope(|scope| {
            ["same", "Same"]
                .map(|model| {
                    let change = remove(&view, "third", model);
                    let start = &barrier;
                    scope.spawn(move || {
                        start.wait();
                        apply(ws, change)
                    })
                })
                .map(|handle| handle.join().unwrap())
        });
        assert_eq!(
            results.iter().filter(|result| result.is_ok()).count(),
            1,
            "{results:?}"
        );
        let error = results.into_iter().find_map(Result::err).unwrap();
        assert_eq!(
            error.downcast_ref::<ChangeError>(),
            Some(&ChangeError::Revision)
        );
        assert_eq!(read(ws).unwrap().unwrap().models.len(), 3);
    }

    #[test]
    fn adds_require_a_current_tool_capable_route_on_the_same_connection() {
        use codewhale_config::catalog::{
            CatalogOffering, ProviderCatalogDelta, base_url_fingerprint, now_unix,
        };
        let _home = crate::test_support::SealedHome::new();
        let _catalog = crate::provider_lake::lock_live_snapshot();
        crate::provider_catalog_live::reset_cache_for_test();
        let ws = tempfile::tempdir().unwrap();
        let ws = ws.path();
        let fleet = fixture();
        save_fleet(&fleet, FleetScope::Personal, ws).unwrap();
        set_selected(&fleet.name, FleetScope::Personal, ws).unwrap();
        let view = read(ws).unwrap().unwrap();
        let config: Config = toml::from_str(
            r#"
            [providers.primary]
            kind = "openai-compatible"
            base_url = "http://127.0.0.1:18091/v1"
            api_key = "fixture-primary-key"
            [providers.secondary]
            kind = "openai-compatible"
            base_url = "http://127.0.0.1:18091/v1"
            api_key = "fixture-secondary-key"
        "#,
        )
        .unwrap();
        let health = ProviderReadinessSnapshot::default();
        let primary = config.resolve_provider_pin_identity("primary").unwrap();
        let base = config.base_url_for_route(&primary);
        let ticket = crate::provider_catalog_live::begin_scoped_refresh(&config, &primary, &base)
            .expect("bind the test catalog to the primary connection before publishing it");
        crate::provider_catalog_live::record_success_if_current(
            &ticket,
            ProviderCatalogDelta {
                provider: primary.key.to_string(),
                base_url_fingerprint: base_url_fingerprint(&base),
                fetched_at: now_unix(),
                offerings: [
                    ("same", Some(true)),
                    ("unknown", None),
                    ("unsupported", Some(false)),
                ]
                .into_iter()
                .map(|(id, tool_call)| CatalogOffering {
                    provider: primary.key.to_string(),
                    wire_model_id: id.into(),
                    endpoint_key: "chat".into(),
                    tool_call,
                    model_type: Some("chat".into()),
                    ..Default::default()
                })
                .collect(),
            },
        )
        .unwrap();
        let inventory = exact_route_inventory(&config, &primary, &health, &[]).unwrap();
        let add = |provider: &str, model: &str, selected: &str| {
            let selection = &inventory
                .models
                .iter()
                .find(|row| row.model == selected)
                .unwrap_or_else(|| panic!("missing advertised fixture model {selected}"))
                .selection;
            let change = serde_json::from_value(json!({
                "action": "add",
                "provider": provider,
                "model": model,
                "selection": selection,
                "expected_revision": view.revision,
            }))
            .unwrap();
            update(ws, &config, &health, change)
        };
        assert_eq!(
            add("secondary", "same", "same")
                .unwrap_err()
                .downcast_ref::<ChangeError>(),
            Some(&ChangeError::Binding)
        );
        for (model, selected) in [
            ("same", "unknown"),
            ("unknown", "unknown"),
            ("unsupported", "unsupported"),
        ] {
            assert_eq!(
                add("primary", model, selected)
                    .unwrap_err()
                    .downcast_ref::<ChangeError>(),
                Some(&ChangeError::Inventory)
            );
        }
        let saved = add("primary", "same", "same").unwrap();
        let last = saved.models.last().unwrap();
        assert!(last.removable && last.roles.is_empty());
        assert_eq!(last.provider, "primary");
        assert_eq!(
            crate::fleet::members::fleet_models(ws).unwrap().len(),
            view.models.len() + 1
        );
    }
}
