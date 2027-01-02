use codewhale_engine::mcp::McpServerSnapshot;
use codewhale_engine::mcp::account_connector::{
    self, AccountConnectorsListing, AccountConnectorsState, SERVER,
};
use codewhale_localization::{Locale, MessageId, tr};

use super::{
    ExtensionAction, ExtensionGroup, ExtensionItem, ExtensionTone, RowActionDisposition, localize,
};
use crate::tui::app::App;

pub(super) fn account_group(app: &App, locale: Locale) -> ExtensionGroup {
    let context = account_connector::profile_context(
        app.config_profile.as_deref(),
        &app.workspace,
        &app.mcp_config_path,
    );
    let listing = account_connector::listing(
        context.as_ref(),
        account_connector::switched_on(&app.mcp_config_path),
    );
    let observed = app
        .mcp_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.servers.iter().find(|row| row.name == SERVER));
    let connecting = app.mcp_connecting.iter().any(|name| name == SERVER);
    ExtensionGroup {
        id: "account".into(),
        label: tr(locale, MessageId::AccountConnectorsName).into_owned(),
        items: vec![account_item(&listing, observed, connecting, locale)],
    }
}

fn command(
    locale: Locale,
    label: MessageId,
    command: String,
    disposition: RowActionDisposition,
) -> ExtensionAction {
    ExtensionAction::Command {
        label: tr(locale, label).into_owned(),
        command,
        disposition,
    }
}

fn account_item(
    listing: &AccountConnectorsListing,
    observed: Option<&McpServerSnapshot>,
    connecting: bool,
    locale: Locale,
) -> ExtensionItem {
    use AccountConnectorsState::{Off, Ready, SignedOut, Unavailable};
    let text = |id| tr(locale, id).into_owned();
    let on = listing.state != Off;
    let mut item = ExtensionItem {
        id: SERVER.into(),
        label: SERVER.into(),
        description: String::new(),
        state: text(MessageId::HotbarSetupStatusReady),
        tone: ExtensionTone::Idle,
        detail: text(MessageId::ExtensionsMcpNotConnectedYet),
        action: None,
        toggle: Some(command(
            locale,
            if on {
                MessageId::ExtensionsActionDisable
            } else {
                MessageId::ExtensionsActionEnable
            },
            format!("/mcp {} {SERVER}", if on { "disable" } else { "enable" }),
            RowActionDisposition::InPlace,
        )),
        update: None,
        remove: None,
    };
    let failure = listing
        .reason
        .as_ref()
        .or_else(|| observed.and_then(|row| row.error.as_ref()));
    match (listing.state, observed.filter(|row| row.connected), failure) {
        (Off, ..) => {
            item.state = text(MessageId::ExtensionsStateOff);
            item.detail = text(MessageId::AccountConnectorsOffDetail);
        }
        (SignedOut, ..) => {
            item.state = text(MessageId::AccountConnectorsSignedOut);
            item.detail = localize(
                locale,
                MessageId::AccountConnectorsSignInFirst,
                &[("command", "/login")],
            );
            item.action = Some(command(
                locale,
                MessageId::ProviderRowSignIn,
                "/login".into(),
                RowActionDisposition::LeavePanel,
            ));
        }
        (Ready, Some(row), _) => {
            item.state = text(MessageId::ExtensionsStateConnected);
            item.tone = ExtensionTone::Ready;
            item.detail = localize(
                locale,
                MessageId::AccountConnectorsReadyDetail,
                &[("count", &row.tools.len().to_string())],
            );
        }
        (Ready | Unavailable, _, Some(reason)) => {
            item.state = text(MessageId::ExtensionsStateError);
            item.tone = ExtensionTone::Failure;
            item.detail.clone_from(reason);
            item.action = Some(command(
                locale,
                MessageId::ExtensionsActionReconnect,
                format!("/mcp retry {SERVER}"),
                RowActionDisposition::InPlace,
            ));
        }
        (Ready | Unavailable, ..) if connecting => {
            item.state = "connecting".into();
            item.tone = ExtensionTone::Attention;
        }
        (Ready | Unavailable, ..) => {}
    }
    if item.action.is_none() {
        item.action = Some(ExtensionAction::Status {
            label: item.state.clone(),
        });
    }
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: AccountConnectorsState, reason: Option<&str>) -> ExtensionItem {
        let listing = AccountConnectorsListing {
            state,
            source: None,
            revision: None,
            expires_at: None,
            reason: reason.map(str::to_owned),
        };
        account_item(&listing, None, false, Locale::En)
    }

    fn runs(action: &Option<ExtensionAction>) -> Option<&str> {
        action.as_ref().and_then(ExtensionAction::command)
    }

    #[test]
    fn the_row_says_which_state_the_account_is_in_and_offers_the_next_step() {
        let signed_out = row(AccountConnectorsState::SignedOut, None);
        assert_eq!(signed_out.state, "not connected");
        assert!(signed_out.detail.contains("/mcp"));
        assert!(signed_out.detail.contains("CODEWHALE_DEVICE_ENROLLMENT=1"));
        assert_eq!(runs(&signed_out.action), Some("/login"));
        assert!(
            signed_out.detail.contains("/login"),
            "{}",
            signed_out.detail
        );

        let off = row(AccountConnectorsState::Off, None);
        assert_eq!(off.state, "off");
        assert_eq!(runs(&off.toggle), Some("/mcp enable codewhale-account"));

        let ready = row(AccountConnectorsState::Ready, None);
        assert_eq!(ready.state, "ready");
        assert_eq!(runs(&ready.toggle), Some("/mcp disable codewhale-account"));

        let reason = "Codewhale could not be reached. Try again in a few minutes.";
        let failed = row(AccountConnectorsState::Unavailable, Some(reason));
        assert_eq!(failed.detail, reason);
        assert_eq!(failed.tone, ExtensionTone::Failure);
        assert_eq!(runs(&failed.action), Some("/mcp retry codewhale-account"));
        for item in [signed_out, off, ready, failed] {
            assert!(item.remove.is_none());
        }
    }
}
