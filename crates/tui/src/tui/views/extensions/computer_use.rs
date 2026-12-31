use super::plugins::{plugin_row_detail, plugin_row_tone};
use super::*;
use codewhale_plugins::types::LoadedPlugin;

pub(super) const PRODUCT_ID: &str = "codewhale-computer-use";

pub(super) fn product(locale: Locale) -> PluginProduct {
    PluginProduct {
        id: PRODUCT_ID.into(),
        name: "Computer Use".into(),
        description: tr(
            locale,
            MessageId::ExtensionsProductCodewhaleComputerUseDescription,
        )
        .into_owned(),
        publisher: "Codewhale".into(),
        source_reference: "https://github.com/codewhale-hq/codewhale-cu-plugin".into(),
        connector: false,
    }
}

pub(super) enum Source {
    Marketplace(String),
    Companion(String),
}

pub(super) fn source(plugin: &LoadedPlugin) -> Option<Source> {
    use codewhale_plugins::install::computer_use::{companion_install, official_version};
    let version = official_version(plugin)?;
    Some(if companion_install(plugin) {
        Source::Companion(version)
    } else {
        Source::Marketplace(version)
    })
}

pub(super) fn row(
    locale: Locale,
    installed: Option<&LoadedPlugin>,
    source: Option<Source>,
    supported: bool,
) -> ExtensionItem {
    let mut item = product(locale).into_row(locale);
    let unavailable = || ExtensionAction::Status {
        label: tr(locale, MessageId::PickerActionUnavailable).into_owned(),
    };
    if installed.is_some() && source.is_none() {
        item.state = tr(locale, MessageId::PickerActionUnavailable).into_owned();
        item.tone = ExtensionTone::Attention;
        item.description = tr(locale, MessageId::ExtensionsComputerUseConflict).into_owned();
        item.action = Some(unavailable());
        return item;
    }

    let on = installed.is_some_and(|plugin| plugin.enabled);
    let state = if on {
        MessageId::ExtensionsStateOn
    } else {
        MessageId::ExtensionsStateOff
    };
    item.state = format!("[{}]", sentence_case(&tr(locale, state)));
    if !supported && !on {
        item.state.push_str(&format!(
            " · {}",
            tr(locale, MessageId::ExtensionsStateWrongComputer)
        ));
        item.description = tr(locale, MessageId::ExtensionsComputerUsePlatforms).into_owned();
        item.action = Some(unavailable());
        return item;
    }

    let command = |label, verb: &str| ExtensionAction::Command {
        label: tr(locale, label).into_owned(),
        command: format!("/plugin computer-use {verb}"),
        disposition: RowActionDisposition::InPlace,
    };
    let needs_review = installed.is_some_and(|plugin| !plugin.trusted());
    if let Some((plugin, source)) = installed.zip(source) {
        item.tone = plugin_row_tone(plugin);
        let origin = match source {
            Source::Marketplace(version) => {
                if supported {
                    item.update = Some(command(MessageId::ExtensionsComputerUseUpdate, "update"));
                }
                format!("Codewhale · v{version}")
            }
            Source::Companion(version) => format!("Codewhale Computer Use.app · v{version}"),
        };
        item.detail = format!("{origin} · {}", plugin_row_detail(locale, plugin));
        if needs_review {
            item.state.push_str(&format!(
                " · {}",
                tr(locale, MessageId::ExtensionsStateNeedsReview)
            ));
        } else if on && !plugin.active() {
            item.state.push_str(&format!(
                " · {}",
                tr(locale, MessageId::CmdPluginOwnerInactive)
            ));
        }
    } else {
        item.detail = tr(locale, MessageId::ExtensionsComputerUseSetup).into_owned();
    }
    let toggle = if on {
        command(MessageId::ExtensionsActionDisable, "off")
    } else if needs_review {
        command(MessageId::ExtensionsActionReview, "on")
    } else {
        command(MessageId::ExtensionsActionEnable, "on")
    };
    item.action = Some(toggle.clone());
    item.toggle = Some(toggle);
    item
}
