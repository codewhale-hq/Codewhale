use super::*;

fn login() -> CloudCommand {
    CloudCommand::Login(CloudLoginArgs {
        no_open: true,
        timeout_seconds: 1,
    })
}

#[test]
fn account_sign_in_is_open_with_a_local_fallback_message() {
    const { assert!(ACCOUNT_SIGN_IN_OPEN) };
    let english = codewhale_localization::tr(
        codewhale_localization::Locale::En,
        codewhale_localization::MessageId::AccountSignInClosed,
    );
    assert!(english.contains("not open yet"));
    assert!(english.contains("/connect"));
}

#[test]
fn closed_accounts_refuse_only_a_new_sign_in() {
    assert!(account_command_is_closed(false, &login()));
    for command in [
        CloudCommand::Status,
        CloudCommand::Whoami,
        CloudCommand::Logout,
    ] {
        assert!(!account_command_is_closed(false, &command));
    }
    assert!(!account_command_is_closed(true, &login()));
}
