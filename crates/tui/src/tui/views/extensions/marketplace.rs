use super::plugins::{
    plugin_row_action, plugin_row_description, plugin_row_detail, plugin_row_label,
    plugin_row_state, plugin_row_tone,
};
use super::*;
use crate::commands::groups::plugins::render::{ReviewTextContext, escape_review_text};

/// Pinned review metadata only. These rows do not contain install commands,
/// do not fetch anything, and do not grant trust. The source-specific plugin
/// manifests produced by the packaging lane remain the installation authority.
///
/// Every row here must resolve to a real action in
/// [`ExtensionsSnapshot::with_recommended_actions`]. Rows that could only
/// ever render `unavailable` — Browser Use, the sandbox runtime — were
/// removed: a recommendation a person cannot act on is an advertisement, and
/// it made the tab read as a list of things Codewhale would not do.
pub(super) fn reviewed_product_catalog(locale: Locale) -> Vec<PluginProduct> {
    vec![
        // First-party computer use. This is the only computer-use product
        // row: third-party desktop-control MCPs are not recommended here.
        PluginProduct {
            id: "codewhale-computer-use".into(),
            name: "Computer Use".into(),
            description: tr(
                locale,
                MessageId::ExtensionsProductCodewhaleComputerUseDescription,
            )
            .into_owned(),
            publisher: "Codewhale".into(),
            source_reference: "https://github.com/codewhale-hq/codewhale-cu-plugin".into(),
            connector: false,
        },
        PluginProduct {
            id: "playwright-browser".into(),
            name: "Playwright Browser".into(),
            description: tr(locale, MessageId::ExtensionsProductPlaywrightDescription).into_owned(),
            publisher: "Microsoft".into(),
            source_reference: "microsoft/playwright-mcp".into(),
            connector: true,
        },
        PluginProduct {
            id: "chrome-devtools".into(),
            name: "Chrome DevTools".into(),
            description: tr(locale, MessageId::ExtensionsProductChromeDescription).into_owned(),
            publisher: "Chrome DevTools".into(),
            source_reference: "ChromeDevTools/chrome-devtools-mcp".into(),
            connector: true,
        },
    ]
}

pub(super) fn marketplace_model(app: &App, locale: Locale) -> ExtensionsTabModel {
    use codewhale_plugins::marketplace::document::{
        CatalogInstallResolution, resolve_candidate_install,
    };
    let Some(store) = codewhale_plugins::marketplace::store::MarketplaceStore::open(
        app.plugin_registry.state_path(),
    ) else {
        return ExtensionsTabModel {
            groups: Vec::new(),
            problem: Some(tr(locale, MessageId::ExtensionsMarketplaceUnavailable).into_owned()),
        };
    };
    let state = match store.load() {
        Ok(state) => state,
        Err(error) => {
            return ExtensionsTabModel {
                groups: Vec::new(),
                problem: Some(error),
            };
        }
    };
    let groups = state
        .catalogs()
        .values()
        .map(|stored| {
            let catalog = &stored.catalog;
            ExtensionGroup {
                id: catalog.id.as_str().to_string(),
                label: catalog
                    .display_name
                    .clone()
                    .unwrap_or_else(|| catalog.name.clone()),
                items: catalog
                    .candidates
                    .iter()
                    .map(|candidate| {
                        let resolution =
                            resolve_candidate_install(stored, candidate, &app.plugin_registry);
                        if let CatalogInstallResolution::AlreadyPresent { plugin, .. } = &resolution
                        {
                            // A catalog name match is only occupancy. Show and
                            // review the actual local bundle, not catalog claims.
                            return ExtensionItem {
                                id: candidate.id.as_str().to_string(),
                                tone: plugin_row_tone(plugin),
                                label: plugin_row_label(plugin),
                                description: plugin_row_description(locale, plugin),
                                state: plugin_row_state(locale, plugin),
                                detail: plugin_row_detail(locale, plugin),
                                action: Some(plugin_row_action(locale, plugin)),
                                toggle: None,
                                remove: None,
                            };
                        }
                        available_row(locale, catalog.id.as_str(), candidate, &resolution)
                    })
                    .collect(),
            }
        })
        .collect();
    ExtensionsTabModel {
        groups,
        problem: None,
    }
}

fn available_row(
    locale: Locale,
    catalog: &str,
    candidate: &codewhale_plugins::marketplace::types::MarketplaceCandidate,
    resolution: &codewhale_plugins::marketplace::document::CatalogInstallResolution<'_>,
) -> ExtensionItem {
    use codewhale_plugins::marketplace::document::CatalogInstallResolution;

    let plain = |value: &str| escape_review_text(value, ReviewTextContext::Plain);
    let present = |value: &&str| !value.trim().is_empty();
    let author = candidate
        .author
        .as_deref()
        .filter(present)
        .or(candidate.provenance.publisher.as_deref())
        .filter(present)
        .map(|author| {
            localize(
                locale,
                MessageId::ExtensionsByAuthor,
                &[("author", &plain(author))],
            )
        });
    let refused = |reason: &str| {
        let reason = crate::commands::contract::key_to_plugin_message_id(reason)
            .map_or_else(|| reason.to_string(), |id| tr(locale, id).into_owned());
        localize(
            locale,
            MessageId::ExtensionsCantInstallReason,
            &[("reason", &plain(&reason))],
        )
    };
    let fits = codewhale_plugins::recommend::catalog_os_allows(
        candidate.when.as_ref(),
        std::env::consts::OS,
    );
    let (state, note, installable) = match resolution {
        CatalogInstallResolution::HasErrors { diagnostics } => (
            MessageId::ExtensionsStateInvalid,
            Some(refused(diagnostics)),
            false,
        ),
        CatalogInstallResolution::Unsupported { reason }
        | CatalogInstallResolution::AlreadyPresent { reason, .. } => (
            MessageId::ExtensionsStateCantInstall,
            Some(refused(reason)),
            false,
        ),
        CatalogInstallResolution::Supported { .. } if !fits => {
            (MessageId::ExtensionsStateWrongComputer, None, false)
        }
        CatalogInstallResolution::Supported { .. } => (
            MessageId::ExtensionsStateNotInstalled,
            Some(tr(locale, MessageId::ExtensionsStaysOff).into_owned()),
            true,
        ),
    };
    ExtensionItem {
        id: candidate.id.as_str().to_string(),
        tone: if candidate.has_errors() {
            ExtensionTone::Failure
        } else {
            ExtensionTone::Idle
        },
        label: plain(
            candidate
                .display_name
                .as_deref()
                .filter(present)
                .unwrap_or(&candidate.name),
        ),
        description: candidate
            .description
            .as_deref()
            .map(plain)
            .unwrap_or_default(),
        state: tr(locale, state).into_owned(),
        detail: author
            .into_iter()
            .chain(note)
            .collect::<Vec<_>>()
            .join(" · "),
        action: Some(if installable {
            ExtensionAction::Command {
                label: tr(locale, MessageId::ExtensionsActionAdd).into_owned(),
                command: format!("/plugin marketplace preview {catalog} {}", candidate.name),
                disposition: RowActionDisposition::InPlace,
            }
        } else {
            ExtensionAction::Status {
                label: tr(locale, MessageId::PickerActionUnavailable).into_owned(),
            }
        }),
        toggle: None,
        remove: None,
    }
}

const RECOMMENDED_LIMIT: usize = 3;

fn suggestion_name(id: &str) -> &str {
    match id {
        "codewhale-computer-use" => "computer-use",
        "playwright-browser" => "playwright",
        other => other,
    }
}

fn adds_something_new(item: &ExtensionItem) -> bool {
    item.tone == ExtensionTone::Idle
        && item
            .action
            .as_ref()
            .and_then(ExtensionAction::command)
            .is_some_and(|command| {
                command.starts_with("/plugin marketplace preview ")
                    || command.starts_with("/mcp recommendations ")
            })
}

impl ExtensionsSnapshot {
    pub(super) fn with_installed_recommendations(mut self, app: &App) -> Self {
        let locale = app.ui_locale;
        let Some((reviewed, catalogs)) = self
            .tab(ExtensionsTab::Marketplace)
            .groups
            .split_first()
            .filter(|(first, _)| first.id == "recommended")
        else {
            return self;
        };
        let recommended = reviewed
            .items
            .iter()
            .filter(|item| {
                adds_something_new(item)
                    && !app.plugin_cta.dismissed.contains(suggestion_name(&item.id))
            })
            .take(RECOMMENDED_LIMIT)
            .map(|item| ExtensionItem {
                id: format!("recommended:{}", item.id),
                ..item.clone()
            })
            .collect::<Vec<_>>();
        let available = catalogs
            .iter()
            .map(|group| group.items.len())
            .sum::<usize>();
        let mut added = Vec::new();
        if !recommended.is_empty() {
            added.push(ExtensionGroup {
                id: "recommended".into(),
                label: tr(locale, MessageId::ExtensionsGroupRecommended).into_owned(),
                items: recommended,
            });
        }
        if available > 0 {
            added.push(ExtensionGroup {
                id: "browse".into(),
                label: ExtensionsTab::Marketplace.label(locale),
                items: vec![ExtensionItem {
                    id: "browse-all".into(),
                    label: localize(
                        locale,
                        MessageId::ExtensionsBrowseAll,
                        &[("count", &available.to_string())],
                    ),
                    description: String::new(),
                    state: String::new(),
                    tone: ExtensionTone::Idle,
                    detail: String::new(),
                    action: Some(ExtensionAction::SwitchTab {
                        label: tr(locale, MessageId::LaunchHintOpen).into_owned(),
                        tab: ExtensionsTab::Marketplace,
                    }),
                    toggle: None,
                    remove: None,
                }],
            });
        }
        let groups = &mut self.tabs[ExtensionsTab::Plugins.index()].groups;
        let position = groups
            .iter()
            .position(|group| group.id == "problems")
            .unwrap_or(groups.len());
        drop(groups.splice(position..position, added));
        self
    }
}
