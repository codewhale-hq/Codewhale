use std::borrow::Cow;

use codewhale_localization::{Locale, MessageId, tr};

use crate::tui::history::{NoticeCell, NoticeKind};

pub(crate) fn no_model_connected(locale: Locale, save_command: Option<&str>) -> NoticeCell {
    let mut hint = tr(locale, MessageId::NoticeConnectModelHint).into_owned();
    if let Some(command) = save_command {
        hint.push('\n');
        hint.push_str(&tr(locale, MessageId::DispatchNotSentSaveKey).replace("{command}", command));
    }
    NoticeCell::new(
        NoticeKind::NeedsAction,
        tr(locale, MessageId::NoticeNoModelTitle),
        tr(locale, MessageId::DispatchNotSentNoModel),
    )
    .with_hint(hint)
}

pub(crate) fn key_rejected(locale: Locale, message_restored: bool) -> NoticeCell {
    let body = if message_restored {
        MessageId::AuthRejectedRecovery
    } else {
        MessageId::AuthRejectedNotRestored
    };
    NoticeCell::new(
        NoticeKind::NeedsAction,
        tr(locale, MessageId::NoticeKeyRejectedTitle),
        tr(locale, body),
    )
    .with_hint(tr(locale, MessageId::NoticeUpdateKeyHint))
}

pub(crate) fn sign_in_failed(
    locale: Locale,
    provider: &str,
    current: Option<&str>,
    error: String,
) -> NoticeCell {
    NoticeCell::new(
        NoticeKind::Error,
        tr(locale, MessageId::NoticeSignInFailedTitle).replace("{provider}", provider),
        current.map_or(Cow::Borrowed(""), |_| {
            tr(locale, MessageId::NoticeSignInFailedBody)
        }),
    )
    .with_hint(tr(locale, MessageId::NoticeTryProviderHint))
    .with_detail(error)
}

pub(crate) fn provider_switch_failed(
    locale: Locale,
    requested: &str,
    current: Option<&str>,
    error: String,
) -> NoticeCell {
    let body = match current {
        Some(current) if current != requested => {
            tr(locale, MessageId::NoticeSwitchFailedBody).replace("{provider}", current)
        }
        Some(_) => tr(locale, MessageId::NoticeSignInFailedBody).into_owned(),
        None => String::new(),
    };
    NoticeCell::new(
        NoticeKind::Error,
        tr(locale, MessageId::NoticeSwitchFailedTitle).replace("{provider}", requested),
        body,
    )
    .with_hint(tr(locale, MessageId::NoticeTryProviderHint))
    .with_detail(error)
}
