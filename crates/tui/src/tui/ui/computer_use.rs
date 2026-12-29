use super::*;
use crate::tui::app::{ComputerUseAction, ComputerUseRequest};
use crate::tui::views::ModalView;
use codewhale_command_contract::handler::CommandCapabilities;
use codewhale_net::network_policy::{Decision, NetworkPolicy};
use codewhale_plugins::host_services::{PersonVia, PluginApprover, ReviewApproval};
use codewhale_plugins::install::computer_use as installer;
use codewhale_plugins::install::{DEFAULT_MAX_SIZE_BYTES, PreparedRemote, RemotePreviewOutcome};
use codewhale_plugins::mutation::{
    self, PluginMutationContext, PluginMutationOutcome, PluginMutationRequest,
};
use codewhale_plugins::types::LoadedPlugin;
use std::sync::Arc;

mod download;

const NAME: &str = "computer-use";
const TITLE: &str = "Computer Use";
const HOSTS: [&str; 3] = [
    "api.github.com",
    "github.com",
    "release-assets.githubusercontent.com",
];

fn identity(plugin: &LoadedPlugin) -> String {
    format!(
        "{}:{}:{}",
        plugin.id.as_str(),
        plugin.review_token(),
        plugin.state_generation
    )
}

fn checked_identity(app: &App) -> Result<Option<String>, String> {
    app.plugin_registry
        .get(NAME)
        .map(|plugin| {
            installer::official_version(plugin)
                .map(|_| identity(plugin))
                .ok_or_else(|| {
                    app.tr(MessageId::ExtensionsComputerUseConflict)
                        .into_owned()
                })
        })
        .transpose()
}

fn show_result(app: &mut App, message: String, level: StatusToastLevel) {
    if app.view_stack.extensions_is_top() || matches!(level, StatusToastLevel::Error) {
        super::overlays::open_text_pager(app, TITLE.to_owned(), message);
        app.needs_redraw = true;
    } else {
        app.show_command_result(message, level);
    }
}

fn fail(app: &mut App, error: &str) {
    let message = app
        .tr(MessageId::CmdPluginActionFailed)
        .replace("{error}", error);
    show_result(app, message, StatusToastLevel::Error);
}

fn policy(app: &App, config: &Config) -> Result<NetworkPolicy, String> {
    let current = codewhale_plugins::providers::load_config(None, None)
        .map_err(|error| format!("{error:#}"))?;
    let saved = current.network.map(NetworkPolicy::from).unwrap_or_default();
    let mut network = config
        .network
        .clone()
        .map(NetworkPolicy::from)
        .unwrap_or_default();
    for host in HOSTS {
        if network.decide(host) == Decision::Deny || saved.decide(host) == Decision::Deny {
            return Err(app
                .tr(MessageId::PluginComputerUseBlocked)
                .replace("{host}", host));
        }
        network.add_allow(host);
    }
    Ok(network)
}

fn width(app: &App) -> u16 {
    app.viewport
        .last_transcript_area
        .map_or(80, |area| area.width)
        .saturating_sub(2)
}

fn prompt(app: &mut App, text: &str, details: Option<&str>, action: ComputerUseAction) {
    let pager = match details {
        Some(details) => {
            PagerView::overview_pages(TITLE.to_string(), text, details, width(app), app.ui_locale)
        }
        None => PagerView::from_text(TITLE, text, width(app)),
    };
    let confirm = app.tr(MessageId::PagerActionConfirm).into_owned();
    app.view_stack.push(pager.with_destructive_action(
        'y',
        confirm.clone(),
        confirm,
        ViewEvent::ComputerUseConfirmed(action),
    ));
    app.needs_redraw = true;
}

fn review(app: &mut App) -> Result<(), String> {
    let expected = checked_identity(app)?
        .ok_or_else(|| app.tr(MessageId::PluginComputerUseChanged).into_owned())?;
    let result = {
        let mut bundle = app.command_contexts_with_config(None);
        let mut parts = bundle
            .contexts(CommandCapabilities::PRESENTATION.union(CommandCapabilities::PLUGIN))
            .into_parts();
        let (Some(presentation), Some(plugin)) =
            (parts.presentation.as_deref_mut(), parts.plugin.as_deref())
        else {
            return Err(TITLE.to_string());
        };
        commands::groups::plugins::review_bundle(presentation, plugin, NAME)
    };
    let Some(AppAction::OpenCommandReview {
        content, details, ..
    }) = result.action
    else {
        return Err(result.message.unwrap_or_default());
    };
    let access = app.tr(MessageId::PluginComputerUseAccess);
    let setup = app.tr(MessageId::PluginComputerUseRequirements);
    let helper = if cfg!(target_os = "macos") {
        "\nmacOS · Codewhale Computer Use.app · https://codewhale.net/computer-use"
    } else {
        ""
    };
    let text = format!("{access}\n{setup}{helper}\n\n{content}");
    prompt(
        app,
        &text,
        details.as_deref(),
        ComputerUseAction::Approve { expected },
    );
    Ok(())
}

fn refresh(app: &mut App) {
    app.plugin_registry = app.plugin_registry.rediscover_for_workspace(&app.workspace);
    app.refresh_skill_cache();
    app.refresh_agent_approved_plugins_notice();
    if app.view_stack.extensions_is_top() {
        let snapshot = crate::tui::views::extensions::ExtensionsSnapshot::from_app(app);
        app.view_stack.refresh_extensions(snapshot);
    }
    app.needs_redraw = true;
}

async fn toggle(
    app: &mut App,
    config: &mut Config,
    engine: &mut EngineHandle,
    enable: bool,
    approval: Option<&str>,
) -> Result<(), String> {
    let changed = || app.tr(MessageId::PluginComputerUseChanged).into_owned();
    let current = checked_identity(app)?.ok_or_else(changed)?;
    let plugin = app.plugin_registry.get(NAME).ok_or_else(changed)?;
    if enable {
        if approval.is_some_and(|expected| expected != current) {
            return Err(changed());
        }
        let dir = app.plugin_registry.user_plugins_dir().ok_or_else(changed)?;
        installer::verify_installed(plugin, dir, DEFAULT_MAX_SIZE_BYTES)
            .await
            .map_err(|error| format!("{error:#}"))?;
        if !plugin.applicable {
            return Err(app
                .tr(MessageId::PluginComputerUseRequirements)
                .into_owned());
        }
        if approval.is_some() {
            let person = PluginApprover::person(PersonVia::Terminal);
            Arc::make_mut(&mut app.plugin_registry).trust_and_enable_by(
                NAME,
                ReviewApproval {
                    approved_by: person.clone(),
                    host_services: None,
                },
                person,
            )?;
        } else if !plugin.trusted()
            || plugin
                .approved_by
                .as_ref()
                .is_some_and(|who| matches!(who, PluginApprover::Agent(_)))
        {
            return review(app);
        } else {
            Arc::make_mut(&mut app.plugin_registry).enable(NAME)?;
        }
    } else {
        let generation = plugin.state_generation;
        if !Arc::make_mut(&mut app.plugin_registry).disable_expecting(NAME, generation)? {
            return Err(app.tr(MessageId::PluginComputerUseChanged).into_owned());
        }
        app.active_skill = None;
        app.active_skill_provenance = None;
    }
    refresh(app);
    super::apply::refresh_plugin_runtime(app, config, engine).await;
    if enable
        && !app
            .plugin_registry
            .get(NAME)
            .is_some_and(LoadedPlugin::active)
    {
        return Err(app.tr(MessageId::CmdPluginOwnerInactive).into_owned());
    }
    let label = if enable {
        MessageId::PluginChangedActionEnabled
    } else {
        MessageId::PluginChangedActionDisabled
    };
    let message = app
        .tr(MessageId::CmdPluginBundleMutationSuccess)
        .replace("{name}", TITLE)
        .replace("{action}", &app.tr(label));
    app.show_command_result(message, StatusToastLevel::Success);
    Ok(())
}

async fn install(
    app: &mut App,
    config: &mut Config,
    engine: &mut EngineHandle,
    previous: Option<String>,
    prepared: Arc<PreparedRemote>,
) -> Result<(), String> {
    let network = policy(app, config)?;
    if previous != checked_identity(app)? {
        return Err(app.tr(MessageId::PluginComputerUseChanged).into_owned());
    }
    let context = PluginMutationContext {
        network: &network,
        max_size: DEFAULT_MAX_SIZE_BYTES,
    };
    let receipt = if previous.is_some() {
        mutation::update_computer_use(&prepared, &context, &app.plugin_registry).await
    } else {
        let request = PluginMutationRequest::InstallRemoteExact {
            expected_content_hash: prepared.content_hash.clone(),
            prepared: Arc::unwrap_or_clone(prepared),
        };
        mutation::execute(request, &context, Arc::make_mut(&mut app.plugin_registry)).await
    }
    .map_err(|error| format!("{error:#}"))?;
    mutation::check_network_outcome(&receipt.outcome).map_err(|error| format!("{error:#}"))?;
    if receipt.outcome == PluginMutationOutcome::NoChange {
        let message = app.tr(MessageId::PluginComputerUseCurrent).into_owned();
        show_result(app, message, StatusToastLevel::Success);
        return Ok(());
    }
    let running = app
        .plugin_registry
        .get(NAME)
        .filter(|p| p.enabled)
        .map(|p| p.state_generation);
    let disabled = if let Some(generation) = running {
        Arc::make_mut(&mut app.plugin_registry).disable_expecting(NAME, generation)
    } else {
        Ok(true)
    };
    refresh(app);
    if running.is_some() {
        super::apply::refresh_plugin_runtime(app, config, engine).await;
    }
    let Some(installed) = app.plugin_registry.get(NAME) else {
        return Err(app.tr(MessageId::PluginComputerUseChanged).into_owned());
    };
    if !disabled?
        || installed.enabled
        || receipt.installed_content_hash.as_ref() != Some(&installed.content_hash)
    {
        return Err(app.tr(MessageId::PluginComputerUseChanged).into_owned());
    }
    review(app)
}

pub(super) async fn request(
    app: &mut App,
    config: &mut Config,
    engine: &mut EngineHandle,
    request: ComputerUseRequest,
) {
    let previous = match checked_identity(app) {
        Ok(previous) => previous,
        Err(error) => return fail(app, &error),
    };
    if request == ComputerUseRequest::Update {
        match app.plugin_registry.get(NAME) {
            None => {
                return fail(
                    app,
                    &app.tr(MessageId::CmdPluginBundleNotFound)
                        .replace("{name}", NAME),
                );
            }
            Some(plugin) if installer::companion_install(plugin) => {
                show_result(
                    app,
                    "Codewhale Computer Use.app → /plugin update computer-use".to_owned(),
                    StatusToastLevel::Info,
                );
                return;
            }
            _ => {}
        }
    }
    if request == ComputerUseRequest::Off || request == ComputerUseRequest::On && previous.is_some()
    {
        if let Err(error) =
            toggle(app, config, engine, request == ComputerUseRequest::On, None).await
        {
            fail(app, &error);
        }
        return;
    }
    if !installer::SWITCH_SUPPORTED {
        return fail(
            app,
            &app.tr(MessageId::ExtensionsComputerUsePlatforms)
                .into_owned(),
        );
    }
    if let Err(error) = policy(app, config) {
        return fail(app, &error);
    }
    let mut text = app.tr(MessageId::PluginComputerUseDownload).into_owned();
    if previous.is_some() {
        text.push_str("\n\n");
        text.push_str(&app.tr(MessageId::PluginComputerUseUpdate));
    }
    text.push_str("\n\n");
    text.push_str(&HOSTS.join("\n"));
    prompt(app, &text, None, ComputerUseAction::Download { previous });
}

pub(super) async fn confirm(
    app: &mut App,
    config: &mut Config,
    engine: &mut EngineHandle,
    action: ComputerUseAction,
) {
    let result = match action {
        ComputerUseAction::Approve { expected } => {
            toggle(app, config, engine, true, Some(&expected)).await
        }
        ComputerUseAction::Download { previous } => policy(app, config).map(|network| {
            download::start(app, network, previous);
        }),
        ComputerUseAction::Install { previous, download } => match download {
            Ok(prepared) => install(app, config, engine, previous, prepared).await,
            Err(error) => Err(error),
        },
    };
    if let Err(error) = result {
        fail(app, &error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::test_support::{test_app_with_options, test_tui_options};
    use crate::tui::views::extensions::{ExtensionsTab, ExtensionsView};

    #[test]
    fn computer_use_feedback_stays_visible_above_the_switch() {
        let mut app = test_app_with_options(test_tui_options("."));
        app.view_stack
            .push(ExtensionsView::new(&app, ExtensionsTab::Plugins));
        let blocked = app
            .tr(MessageId::PluginComputerUseBlocked)
            .replace("{host}", "github.com");
        fail(&mut app, &blocked);
        let error = app.view_stack.top_pager_mut().unwrap().body_text();
        assert!(error.contains("github.com"), "{error}");
        app.view_stack.pop();
        assert!(app.view_stack.extensions_is_top());

        let current = app.tr(MessageId::PluginComputerUseCurrent).into_owned();
        show_result(&mut app, current.clone(), StatusToastLevel::Success);
        assert_eq!(app.view_stack.top_pager_mut().unwrap().body_text(), current);
        app.view_stack.pop();
        assert!(app.view_stack.extensions_is_top());
    }
}
