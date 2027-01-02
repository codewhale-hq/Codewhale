use super::*;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    widgets::{Paragraph, Widget, Wrap},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[test]
fn locale_setting_normalizes_supported_tags() {
    assert_eq!(normalize_configured_locale("auto"), Some("auto"));
    assert_eq!(normalize_configured_locale("ja_JP.UTF-8"), Some("ja"));
    assert_eq!(normalize_configured_locale("zh-CN"), Some("zh-Hans"));
    assert_eq!(normalize_configured_locale("zh-TW"), Some("zh-Hant"));
    assert_eq!(normalize_configured_locale("zh_HK.UTF-8"), Some("zh-Hant"));
    assert_eq!(normalize_configured_locale("pt"), Some("pt-BR"));
    assert_eq!(normalize_configured_locale("pt-PT"), Some("pt-BR"));
    assert_eq!(normalize_configured_locale("es"), Some("es-419"));
    assert_eq!(normalize_configured_locale("es-MX"), Some("es-419"));
    assert_eq!(normalize_configured_locale("ca-ES"), Some("ca"));
    assert_eq!(normalize_configured_locale("de_DE.UTF-8"), Some("de"));
    assert_eq!(normalize_configured_locale("fr-FR"), Some("fr"));
    assert_eq!(normalize_configured_locale("id-ID"), Some("id"));
    assert_eq!(normalize_configured_locale("hi_IN.UTF-8"), Some("hi"));
    assert_eq!(normalize_configured_locale("ru-RU"), Some("ru"));
    assert_eq!(normalize_configured_locale("uk_UA.UTF-8"), Some("uk"));
}

#[test]
fn partial_pack_status_tracks_the_shipped_locale_registry() {
    assert!(!configured_locale_is_partial_pack("auto"));
    assert!(!configured_locale_is_partial_pack("system"));
    assert!(!configured_locale_is_partial_pack("zh-Hant"));
    assert!(!configured_locale_is_partial_pack("zh_TW.UTF-8"));
    assert!(!configured_locale_is_partial_pack("vi"));
    assert!(!configured_locale_is_partial_pack("ko"));

    for locale in Locale::shipped() {
        assert_eq!(
            configured_locale_is_partial_pack(locale.tag()),
            locale.is_partial_pack(),
            "{} partial-pack classification drifted",
            locale.tag()
        );
        assert_ne!(
            Locale::shipped_complete().contains(locale),
            locale.is_partial_pack(),
            "{} must be exactly one of complete or partial",
            locale.tag()
        );
    }
}

#[test]
fn locale_resolution_uses_config_then_environment_then_english() {
    assert_eq!(
        resolve_locale_with_env("ja", |_| Some("pt_BR.UTF-8".to_string())),
        Locale::Ja
    );
    assert_eq!(
        resolve_locale_with_env("auto", |key| {
            (key == "LANG").then(|| "zh_CN.UTF-8".to_string())
        }),
        Locale::ZhHans
    );
    assert_eq!(
        resolve_locale_with_env("auto", |key| {
            (key == "LANG").then(|| "zh_TW.UTF-8".to_string())
        }),
        Locale::ZhHant
    );
    assert_eq!(resolve_locale_with_env("auto", |_| None), Locale::En);
}

pub fn missing_message_ids(locale: Locale) -> Vec<MessageId> {
    ALL_MESSAGE_IDS
        .iter()
        .copied()
        .filter(|id| tr(locale, *id).eq(&format!("{id:?}")))
        .collect()
}

fn locale_json_source(locale: Locale) -> &'static str {
    match locale {
        Locale::En => include_str!("../locales/en.json"),
        Locale::Ja => include_str!("../locales/ja.json"),
        Locale::ZhHans => include_str!("../locales/zh-Hans.json"),
        Locale::ZhHant => include_str!("../locales/zh-Hant.json"),
        Locale::PtBr => include_str!("../locales/pt-BR.json"),
        Locale::Es419 => include_str!("../locales/es-419.json"),
        Locale::Vi => include_str!("../locales/vi.json"),
        Locale::Ko => include_str!("../locales/ko.json"),
        Locale::Ca => include_str!("../locales/ca.json"),
        Locale::De => include_str!("../locales/de.json"),
        Locale::Fr => include_str!("../locales/fr.json"),
        Locale::Id => include_str!("../locales/id.json"),
        Locale::Hi => include_str!("../locales/hi.json"),
        Locale::Ru => include_str!("../locales/ru.json"),
        Locale::Uk => include_str!("../locales/uk.json"),
    }
}

#[test]
fn shipped_complete_packs_have_no_missing_core_messages() {
    for locale in Locale::shipped_complete() {
        assert!(
            missing_message_ids(*locale).is_empty(),
            "{} is missing messages",
            locale.tag()
        );
    }
}

#[test]
fn work_stop_confirmation_is_explicitly_localized() {
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        assert_ne!(tr(*locale, MessageId::SidebarStopControl), "stop");
        assert_ne!(
            tr(*locale, MessageId::WorkSurfaceStopConfirmHint),
            "confirm stop · Esc cancels"
        );
    }
}

#[test]
fn coordination_work_chrome_is_explicitly_localized() {
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        assert_ne!(
            tr(*locale, MessageId::CoordinationWorkTitle),
            tr(Locale::En, MessageId::CoordinationWorkTitle),
            "{} fell back to the English Coordination Work title",
            locale.tag()
        );
        assert_ne!(
            tr(*locale, MessageId::CoordinationMetricsNoAuthoritativeSource),
            tr(
                Locale::En,
                MessageId::CoordinationMetricsNoAuthoritativeSource
            ),
            "{} fell back to the English coordination metrics note",
            locale.tag()
        );
    }
}

#[test]
fn context_inspector_and_command_hints_are_explicitly_localized() {
    let ids = [
        MessageId::CtxInspRowCompaction,
        MessageId::CtxInspRowAnchors,
        MessageId::CtxInspCompactionNever,
        MessageId::CtxInspCompactionDetail,
        MessageId::CtxInspCompactionRestored,
        MessageId::CtxInspCompactionPathSummary,
        MessageId::CtxInspCompactionPathPrune,
        MessageId::CtxInspCompactionAssistantKept,
        MessageId::CtxInspAnchorsNone,
        MessageId::CtxInspAnchorsPresent,
        MessageId::KbReasoningDetail,
        MessageId::CmdTurnInspectDescription,
        MessageId::CmdAdvisorDescription,
        MessageId::ModelChangedSessionNote,
        MessageId::AcpFullAccessHint,
    ];
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        for id in ids {
            assert_ne!(
                tr(*locale, id),
                tr(Locale::En, id),
                "{} ships the English text for {id:?}",
                locale.tag()
            );
        }
    }
}

fn raw_locale_messages(locale: Locale) -> serde_json::Map<String, serde_json::Value> {
    serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(locale_json_source(locale))
        .unwrap_or_else(|err| panic!("{} locale json should parse: {err}", locale.tag()))
}

fn raw_locale_keys(locale: Locale) -> std::collections::BTreeSet<String> {
    raw_locale_messages(locale).keys().cloned().collect()
}

fn message_placeholders(value: &str) -> std::collections::BTreeSet<String> {
    value
        .split('{')
        .skip(1)
        .filter_map(|suffix| suffix.split_once('}').map(|(name, _)| name.to_string()))
        .collect()
}

#[test]
fn plugin_owner_report_keeps_translated_state_and_placeholder_parity() {
    let english = raw_locale_messages(Locale::En);
    let keys: Vec<_> = english
        .keys()
        .filter(|key| key.starts_with("CmdPluginOwner"))
        .collect();
    assert_eq!(keys.len(), 7);
    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for key in &keys {
            let original = english[*key].as_str().unwrap();
            let translated = pack[*key].as_str().unwrap();
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(original),
                "{} changed placeholders for {key}",
                locale.tag()
            );
            if *locale != Locale::En {
                assert_ne!(
                    translated,
                    original,
                    "{} left {key} in English",
                    locale.tag()
                );
            }
        }
    }
}

/// #5906: the parked-agent vocabulary is new copy on the busiest rows in
/// the product, so it gets the same hard parity gate coordination copy
/// has — and the recovery line must keep the tool tokens it names, or it
/// tells an operator to type a verb that does not exist.
#[test]
fn parked_agent_copy_is_translated_and_keeps_its_tool_verbs() {
    for locale in Locale::shipped_complete() {
        let word = tr(*locale, MessageId::AgentStatusParked);
        assert!(
            !word.trim().is_empty(),
            "{} has no parked status word",
            locale.tag()
        );
        let recovery = tr(*locale, MessageId::AgentStatusParkedRecovery);
        assert!(
            recovery.contains("resume_from"),
            "{} lost the resume verb the agent tool exposes: {recovery}",
            locale.tag()
        );
        assert!(
            recovery.contains("cancel"),
            "{} lost the dismiss verb: {recovery}",
            locale.tag()
        );
        if *locale == Locale::En {
            continue;
        }
        assert_ne!(
            word,
            tr(Locale::En, MessageId::AgentStatusParked),
            "{} fell back to the English parked status word",
            locale.tag()
        );
        assert_ne!(
            recovery,
            tr(Locale::En, MessageId::AgentStatusParkedRecovery),
            "{} fell back to the English parked recovery line",
            locale.tag()
        );
    }
}

#[test]
fn background_review_complete_packs_translate_copy_and_preserve_placeholders() {
    let english = raw_locale_messages(Locale::En);
    let keys = english
        .keys()
        .filter(|key| {
            key.starts_with("Background") || key.as_str() == "NotificationBackgroundStopped"
        })
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), 13);
    for &locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(locale);
        for key in &keys {
            let source = english[*key].as_str().unwrap();
            let translated = pack
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .expect("translated background key");
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(source),
                "{} {key}",
                locale.tag()
            );
            if locale != Locale::En {
                assert_ne!(translated, source, "{} {key}", locale.tag());
            }
        }
    }
}

#[test]
fn coordination_complete_packs_have_raw_key_and_placeholder_parity() {
    let english = raw_locale_messages(Locale::En);
    let coordination_keys = english
        .keys()
        .filter(|key| key.starts_with("Coordination"))
        .collect::<Vec<_>>();
    assert_eq!(coordination_keys.len(), 39);

    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for key in &coordination_keys {
            let english_value = english
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English {key} must be a string"));
            let translated = pack
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing raw key {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
        }
    }
}

#[test]
fn automation_complete_packs_have_raw_key_and_placeholder_parity() {
    let english = raw_locale_messages(Locale::En);
    let automation_keys = english
        .keys()
        .filter(|key| key.starts_with("Automation"))
        .collect::<Vec<_>>();
    // New room/editor strings are part of the same complete-pack contract.
    assert!(!automation_keys.is_empty());

    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for key in &automation_keys {
            let english_value = english
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English {key} must be a string"));
            let translated = pack
                .get(*key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing raw key {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
        }
    }
}

/// The `/cost` and `/tokens` honesty block is assembled by `{placeholder}`
/// substitution, so a translation that drops or renames one silently ships a
/// line with a literal `{priced}` in it — or worse, omits the count that
/// makes the sentence true. Cost copy is exactly where a mistranslation
/// becomes a false claim about money, so it gets the same hard parity gate
/// the coordination pack has (#4318).
#[test]
fn cost_copy_has_raw_key_and_placeholder_parity_across_complete_packs() {
    let english = raw_locale_messages(Locale::En);
    let cost_keys = english
        .keys()
        .filter(|key| key.starts_with("CmdCost") || key.starts_with("CmdTokensCache"))
        .cloned()
        .collect::<Vec<_>>();
    // Guard against the filter silently matching nothing after a rename.
    assert!(
        cost_keys.len() >= 12,
        "expected the full CmdCost*/CmdTokensCache* set, found {cost_keys:?}"
    );
    // The keys this pass added must be in the set the gate covers.
    for required in [
        "CmdCostEstimateOnly",
        "CmdCostCoverage",
        "CmdCostCoverageUnknownLegacy",
        "CmdCostUnpricedTurns",
        "CmdCostUnpricedClasses",
        "CmdCostPricingProvenance",
        "CmdCostLivePricingDowngraded",
        "CmdCostLivePricingUnavailable",
        "CmdCostRoutesHeader",
        "CmdTokensCacheWriteTotal",
    ] {
        assert!(
            cost_keys.iter().any(|key| key == required),
            "{required} is missing from en.json"
        );
    }

    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for key in &cost_keys {
            let english_value = english
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English {key} must be a string"));
            let translated = pack
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing raw key {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
        }
    }
}

/// Key parity proves a pack *has* the subtotal and audited-route lines; it
/// does not prove anyone translated them. A pack that copies the English
/// string passes every structural gate and still ships English text to a
/// Japanese user — and these two lines are the ones that say a money figure
/// is incomplete and name the routes it was built from, which is exactly
/// the copy a reader must be able to understand (#4318).
#[test]
fn every_complete_pack_localizes_the_subtotal_and_audited_route_copy() {
    for locale in Locale::shipped_complete()
        .iter()
        .filter(|locale| **locale != Locale::En)
    {
        for id in [
            MessageId::CmdCostReportSubtotal,
            MessageId::CmdCostReportUnknown,
            MessageId::CmdCostRoutesHeader,
            MessageId::CmdCostUnknownValue,
            MessageId::CmdCostCoverageUnknownLegacy,
        ] {
            let localized = tr(*locale, id);
            let english = tr(Locale::En, id);
            assert!(
                !localized.trim().is_empty(),
                "{} has empty copy for {id:?}",
                locale.tag()
            );
            assert_ne!(
                localized,
                english,
                "{} still ships the English string for {id:?}",
                locale.tag()
            );
        }
        // The subtotal headline must still carry its amount, and must not
        // reuse the complete-total wording — those two states are the whole
        // point of having separate keys.
        let subtotal = tr(*locale, MessageId::CmdCostReportSubtotal);
        assert!(
            subtotal.contains("{cost}"),
            "{} subtotal headline lost its amount",
            locale.tag()
        );
        assert_ne!(
            subtotal,
            tr(*locale, MessageId::CmdCostReport),
            "{} cannot distinguish a subtotal from a complete total",
            locale.tag()
        );
        // The unknown headline names no amount at all.
        let unknown = tr(*locale, MessageId::CmdCostReportUnknown);
        assert!(
            !unknown.contains("{cost}"),
            "{} unknown headline must not interpolate an amount",
            locale.tag()
        );
    }
}

/// Both money surfaces must say "estimate". `/tokens` quotes the same total
/// as `/cost`, so it cannot present it as settled while `/cost` hedges.
#[test]
fn every_complete_pack_marks_the_cost_total_as_an_estimate() {
    for locale in Locale::shipped_complete() {
        let disclaimer = tr(*locale, MessageId::CmdCostEstimateOnly);
        assert!(
            !disclaimer.trim().is_empty(),
            "{} has no cost estimate disclaimer",
            locale.tag()
        );
        let coverage = tr(*locale, MessageId::CmdCostCoverage);
        assert!(
            coverage.contains("{priced}") && coverage.contains("{turns}"),
            "{} coverage line lost its counts",
            locale.tag()
        );
    }
}

/// `missing_message_ids` is blind to keys that exist in en but not in a
/// "complete" pack — the English fallback returns the English string, so
/// nothing looks missing. Keep the enum, en.json, and ALL_MESSAGE_IDS in
/// exact sync so every other parity gate actually sees every message.
#[test]
fn message_id_list_english_pack_stay_in_exact_sync() {
    let en = raw_locale_keys(Locale::En);
    let ids: std::collections::BTreeSet<String> =
        ALL_MESSAGE_IDS.iter().map(|id| format!("{id:?}")).collect();
    assert_eq!(
        ids.len(),
        ALL_MESSAGE_IDS.len(),
        "ALL_MESSAGE_IDS contains duplicates"
    );
    let unlisted: Vec<_> = en.difference(&ids).collect();
    assert!(
        unlisted.is_empty(),
        "en.json keys absent from ALL_MESSAGE_IDS — every parity test is blind to them: {unlisted:?}"
    );
    let untranslatable: Vec<_> = ids.difference(&en).collect();
    assert!(
        untranslatable.is_empty(),
        "ALL_MESSAGE_IDS entries without an en.json string: {untranslatable:?}"
    );
}

/// Raw key-set parity for every pack that claims completeness, in both
/// directions. This is the test that fails when a new en key ships
/// without translations instead of silently falling back to English.
#[test]
fn shipped_complete_packs_have_raw_key_parity_with_english() {
    let en = raw_locale_keys(Locale::En);
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        let pack = raw_locale_keys(*locale);
        let missing: Vec<_> = en.difference(&pack).collect();
        assert!(
            missing.is_empty(),
            "{} claims completeness but lacks {} key(s); the English fallback hides these at runtime: {missing:?}",
            locale.tag(),
            missing.len()
        );
        let extra: Vec<_> = pack.difference(&en).collect();
        assert!(
            extra.is_empty(),
            "{} defines key(s) en.json lacks: {extra:?}",
            locale.tag()
        );
    }
}

/// #6715 review: the sign-in account summary is filled by `{provider}` and
/// `{account}` substitution, so a pack that drops a placeholder or ships the
/// English sentence would silently name no account or stay untranslated.
#[test]
fn runtime_host_refusals_are_translated_and_keep_their_placeholders() {
    let english = raw_locale_messages(Locale::En);
    for locale in Locale::shipped() {
        if *locale == Locale::En {
            continue;
        }
        let pack = raw_locale_messages(*locale);
        for key in [
            "RuntimeHostNoReachableOwner",
            "RuntimeHostConfigMismatch",
            "RuntimeHostVersionMismatch",
            "RuntimeHostUnanswered",
        ] {
            let source = english[key].as_str().expect("English copy");
            let value = pack[key].as_str().expect("translated copy");
            assert_ne!(value, source, "{key} in {}", locale.tag());
            assert_eq!(
                message_placeholders(value),
                message_placeholders(source),
                "{key} in {}",
                locale.tag()
            );
        }
    }
}

#[test]
fn auth_sign_in_copy_is_translated_and_keeps_its_placeholders() {
    let english = raw_locale_messages(Locale::En);
    let auth_keys = [
        "AuthSignedInAs",
        "AuthSignedInWithoutEmail",
        "AuthReplacedPreviousSignInAs",
        "AuthReplacedPreviousSignIn",
        "AuthSameAccountAsBefore",
    ];

    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        let pack = raw_locale_messages(*locale);
        for key in auth_keys {
            let english_value = english
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English {key} must be a string"));
            let translated = pack
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing raw key {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
            assert_ne!(
                translated,
                english_value,
                "{} ships English for {key}",
                locale.tag()
            );
        }
    }
}

#[test]
fn current_session_pod_worker_copy_has_complete_locale_and_placeholder_parity() {
    let current_session_ids = [
        MessageId::SubagentsNoCurrentSessionFleetWorkers,
        MessageId::SubagentsCurrentSessionFleetWorkersTitle,
        MessageId::SubagentsCurrentSessionFleetWorkerRoles,
        MessageId::SubagentsCurrentSessionFleetWorkersStatus,
    ];
    let modal_ids = [
        MessageId::SubagentsEmptyGuidance,
        MessageId::SubagentsStatusRunning,
        MessageId::SubagentsStatusCompleted,
        MessageId::SubagentsStatusInterrupted,
        MessageId::SubagentsStatusFailed,
        MessageId::SubagentsStatusCancelled,
        MessageId::SubagentsRowStatusInterrupted,
        MessageId::SubagentsRowStatusCancelled,
        MessageId::SubagentsRowStatusBudgetExhausted,
        MessageId::SubagentsSummaryItem,
        MessageId::SubagentsGroupHeading,
        MessageId::SubagentsHeaderRoster,
        MessageId::SubagentsHeaderColumns,
        MessageId::SubagentsActionRefresh,
        MessageId::SubagentsActionSaveInRole,
        MessageId::SubagentsActionRosterSetup,
        MessageId::SubagentsLabelReason,
        MessageId::SubagentsLabelRole,
        MessageId::SubagentsLabelPosture,
        MessageId::SubagentsLabelGit,
        MessageId::SubagentsLabelObjective,
        MessageId::SubagentsLabelResult,
        MessageId::SubagentsPostureDetails,
        MessageId::SubagentsValueOn,
        MessageId::SubagentsValueOff,
        MessageId::SubagentsShellNone,
        MessageId::SubagentsShellReadOnly,
        MessageId::SubagentsShellFull,
        MessageId::SubagentsBranch,
        MessageId::SubagentsBranchWithWorkspace,
        MessageId::SubagentsRoleWorker,
        MessageId::SubagentsRoleScout,
        MessageId::SubagentsRolePlanner,
        MessageId::SubagentsRoleBuilder,
        MessageId::SubagentsRoleVerifier,
        MessageId::SubagentsRoleReviewer,
        MessageId::SubagentsRoleConsultant,
        MessageId::SubagentsRoleCustom,
    ];
    let english = raw_locale_messages(Locale::En);

    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for id in current_session_ids.iter().chain(modal_ids.iter()) {
            let id = *id;
            let key = format!("{id:?}");
            let english_value = english
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English pack is missing {key}"));
            let translated = pack
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing {key}", locale.tag()));

            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
            if *locale != Locale::En && current_session_ids.contains(&id) {
                assert_ne!(
                    translated,
                    english_value,
                    "{} must translate {key} instead of copying English",
                    locale.tag()
                );
            }
        }
    }
}

#[test]
fn home_subagents_keeps_the_current_session_boundary_in_every_complete_pack() {
    let expected = [
        (Locale::Ca, "Treballadors de flota de la sessió actual:"),
        (Locale::De, "Flotten-Worker der aktuellen Sitzung:"),
        (Locale::En, "Agents this session:"),
        (Locale::Es419, "Workers de flota de la sesión actual:"),
        (Locale::Fr, "Workers de la flotte de la session actuelle :"),
        (Locale::Hi, "वर्तमान सत्र के बेड़ा वर्कर:"),
        (Locale::Id, "Worker armada sesi saat ini:"),
        (Locale::Ja, "現在のセッションの艦隊ワーカー："),
        (Locale::Ko, "현재 세션의 플릿 워커:"),
        (Locale::PtBr, "Workers da frota da sessão atual:"),
        (Locale::Ru, "Воркеры флота текущего сеанса:"),
        (Locale::Uk, "Воркери флоту поточного сеансу:"),
        (Locale::Vi, "Worker hạm đội của phiên hiện tại:"),
        (Locale::ZhHans, "本会话的智能体："),
        (Locale::ZhHant, "本工作階段的代理："),
    ];
    assert_eq!(expected.len(), Locale::shipped_complete().len());

    for (locale, value) in expected {
        assert_eq!(
            tr(locale, MessageId::HomeSubagents),
            value,
            "{}",
            locale.tag()
        );
    }
}

#[test]
fn es_419_setup_review_hint_records_only_the_setup_snapshot() {
    assert_eq!(
        tr(Locale::Es419, MessageId::SetupOperateReviewHint),
        "Enter registra esta instantánea de configuración."
    );
}

#[test]
fn status_report_copy_has_placeholder_parity_across_complete_packs() {
    let english = raw_locale_messages(Locale::En);
    let status_ids = ALL_MESSAGE_IDS
        .iter()
        .filter(|id| format!("{id:?}").starts_with("Status"));

    for id in status_ids {
        let key = format!("{id:?}");
        let english_value = english
            .get(&key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("English {key} must be a string"));
        for locale in Locale::shipped_complete() {
            let pack = raw_locale_messages(*locale);
            let translated = pack
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing raw key {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
        }
    }
}

#[test]
fn status_report_copy_preserves_technical_identities_across_complete_packs() {
    let required: &[(MessageId, &[&str])] = &[
        (MessageId::StatusLabelMcp, &["MCP"]),
        (MessageId::StatusContextSourceKimiSafeFloor, &["Kimi Code"]),
        (
            MessageId::StatusWindowOverrideProvider,
            &["[providers.{table}]", "context_window", "config.toml"],
        ),
        (
            MessageId::StatusWindowOverrideActiveProvider,
            &["context_window", "config.toml"],
        ),
        (
            MessageId::StatusSafetyWorkspaceWriteUnenforcedNetworkOn,
            &["workspace-write"],
        ),
        (
            MessageId::StatusSafetyWorkspaceWriteUnenforcedNetworkOff,
            &["workspace-write"],
        ),
        (
            MessageId::StatusSafetyWorkspaceWriteNetworkOn,
            &["workspace-write"],
        ),
        (
            MessageId::StatusSafetyWorkspaceWriteNetworkOff,
            &["workspace-write"],
        ),
        (MessageId::StatusPointers, &["/tokens", "/statusline"]),
    ];

    for locale in Locale::shipped_complete() {
        for (id, literals) in required {
            let translated = tr(*locale, *id);
            for literal in *literals {
                assert!(
                    translated.contains(literal),
                    "{} changed protected literal {literal:?} in {id:?}: {translated}",
                    locale.tag()
                );
            }
        }
    }
}

#[test]
fn config_command_prose_is_translated_in_complete_locales() {
    let ids = [
        MessageId::ConfigCommandSource,
        MessageId::ConfigCommandInvalidValue,
        MessageId::ConfigSearchUpdated,
        MessageId::ConfigPromptSuggestionUpdated,
        MessageId::ConfigNotificationsSetHint,
        MessageId::ConfigNotificationUpdated,
        MessageId::ConfigAuditSearchProvider,
        MessageId::ConfigAuditPromptSuggestion,
        MessageId::ConfigAuditNotifications,
        MessageId::ConfigHelpDiscoverable,
    ];
    for locale in Locale::shipped_complete() {
        for id in ids {
            let localized = tr(*locale, id);
            assert!(!localized.trim().is_empty(), "{} {id:?}", locale.tag());
            if *locale != Locale::En {
                assert_ne!(localized, tr(Locale::En, id), "{} {id:?}", locale.tag());
            }
        }
    }

    assert!(tr(Locale::En, MessageId::ConfigCommandSource).contains("{source}"));
    assert!(tr(Locale::En, MessageId::ConfigCommandInvalidValue).contains("{choices}"));
    assert!(tr(Locale::En, MessageId::ConfigNotificationUpdated).contains("{scope}"));
}

#[test]
fn remote_env_strings_are_explicitly_localized_in_every_complete_pack() {
    let ids = [
        MessageId::CmdRemoteEnvDescription,
        MessageId::CmdRemoteEnvOverview,
        MessageId::CmdRemoteEnvOpening,
        MessageId::CmdRemoteEnvUnavailable,
        MessageId::CmdRemoteEnvSourceCustodyPolicy,
        MessageId::CmdRemoteEnvBrowserLabel,
    ];

    for locale in Locale::shipped_complete() {
        let messages = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
            locale_json_source(*locale),
        )
        .unwrap_or_else(|err| panic!("{} locale JSON should parse: {err}", locale.tag()));
        for id in ids {
            let key = format!("{id:?}");
            let value = messages
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} must explicitly define {key}", locale.tag()));
            assert!(
                !value.trim().is_empty(),
                "{} {key} must not be empty",
                locale.tag()
            );
        }
    }
}

#[test]
fn zh_hant_has_reached_en_parity_and_is_complete() {
    assert!(
        !Locale::ZhHant.is_partial_pack(),
        "zh-Hant is now a complete pack and must not be marked partial"
    );
    assert!(
        Locale::shipped_complete().contains(&Locale::ZhHant),
        "zh-Hant must be included in shipped_complete now that it has full en.json parity"
    );
    let en_keys = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
        locale_json_source(Locale::En),
    )
    .expect("en locale json");
    let zh_hant_keys = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
        locale_json_source(Locale::ZhHant),
    )
    .expect("zh-Hant locale json");
    assert_eq!(
        zh_hant_keys.len(),
        en_keys.len(),
        "zh-Hant must have the same number of keys as en.json"
    );
}

#[test]
fn shipped_setup_strings_are_explicitly_localized() {
    let setup_keys = ALL_MESSAGE_IDS
        .iter()
        .map(|id| format!("{id:?}"))
        .filter(|id| id.starts_with("Setup"))
        .collect::<Vec<_>>();

    for locale in Locale::shipped_complete() {
        let messages = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
            locale_json_source(*locale),
        )
        .unwrap_or_else(|err| panic!("{} locale json should parse: {err}", locale.tag()));
        for key in &setup_keys {
            assert!(
                messages.contains_key(key),
                "{} should define {key} explicitly",
                locale.tag()
            );
        }
    }
}

#[test]
fn zh_hans_constitution_copy_uses_charter_term() {
    let messages = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(
        locale_json_source(Locale::ZhHans),
    )
    .expect("zh-Hans locale json");

    for (key, value) in &messages {
        let Some(value) = value.as_str() else {
            continue;
        };
        for literal_metaphor in ["宪法", "教义", "自由原则", "仓库法则"] {
            assert!(
                !value.contains(literal_metaphor),
                "zh-Hans {key} should use functional terminology instead of {literal_metaphor}: {value}"
            );
        }
    }

    let setup_intro = tr(Locale::ZhHans, MessageId::SetupStepConstitutionWhy);
    assert!(setup_intro.contains("Codewhale"));
    assert!(setup_intro.contains("宪章"));
    assert!(!setup_intro.contains("代码"));
    // The romanized-brand guard lives on `setup_intro` above: the welcome
    // lead names commands, not the product, so asserting "Codewhale" here
    // would only force a brand into copy that does not need one (#5442).
    let welcome = tr(Locale::ZhHans, MessageId::OnboardWelcomeLead);
    assert!(!welcome.contains("代码"));
    assert!(
        tr(
            Locale::ZhHans,
            MessageId::SetupConstitutionFileLoadedUnselected
        )
        .contains("constitution.json")
    );
}

#[test]
fn home_quick_rows_name_flagship_capabilities_in_every_complete_pack() {
    // #5442: /home must name the shipped surfaces a new user never finds
    // from governance copy alone. First-run onboarding no longer carries a
    // command tour — contextual help and /setup own that job — so the
    // flagship-command guard lives on the /home surface that still shows it.
    for locale in Locale::shipped_complete() {
        for id in [
            MessageId::HomeQuickWorkspace,
            MessageId::HomeQuickRestore,
            MessageId::HomeQuickTokens,
        ] {
            let text = tr(*locale, id);
            assert!(!text.trim().is_empty(), "{} {id:?} is empty", locale.tag());
        }
        assert!(
            tr(*locale, MessageId::HomeQuickWorkspace).contains("/workspace"),
            "{} /home lost /workspace",
            locale.tag()
        );
        assert!(
            tr(*locale, MessageId::HomeQuickRestore).contains("/restore"),
            "{} /home lost /restore",
            locale.tag()
        );
        assert!(
            tr(*locale, MessageId::HomeQuickTokens).contains("/tokens"),
            "{} /home lost /tokens",
            locale.tag()
        );
    }
}

#[test]
fn home_quick_action_rows_share_one_command_column_in_every_pack() {
    // The quick-action block is a fixed-width list. The command name and
    // its padding are composed in English and must survive translation
    // byte-for-byte, or the column goes ragged in that locale alone.
    const ROWS: &[MessageId] = &[
        MessageId::HomeQuickWorkspace,
        MessageId::HomeQuickRestore,
        MessageId::HomeQuickTokens,
        MessageId::HomeQuickLinks,
        MessageId::HomeQuickSkills,
        MessageId::HomeQuickConfig,
        MessageId::HomeQuickSettings,
        MessageId::HomeQuickModel,
        MessageId::HomeQuickSubagents,
        MessageId::HomeQuickTaskList,
        MessageId::HomeQuickHelp,
    ];
    for id in ROWS {
        let english = tr(Locale::En, *id);
        let dash = english.find(" - ").expect("quick-action row separator");
        let prefix = &english[..dash + " - ".len()];
        for locale in Locale::shipped_complete() {
            let row = tr(*locale, *id);
            assert!(
                row.starts_with(prefix),
                "{} {id:?} moved the command column: expected prefix {prefix:?}, got {row:?}",
                locale.tag()
            );
        }
    }
}

#[test]
fn restore_copy_never_promises_to_rewind_the_conversation() {
    // #5442: `/restore` rolls *workspace files* back to a snapshot. `/undo`
    // is what drops a conversation turn. Copy that says "rewind a turn"
    // sends new users to the wrong command.
    for locale in Locale::shipped_complete() {
        let text = tr(*locale, MessageId::HomeQuickRestore);
        assert!(
            text.contains("/restore"),
            "{} HomeQuickRestore stopped naming /restore: {text}",
            locale.tag()
        );
    }
    let english = tr(Locale::En, MessageId::HomeQuickRestore);
    assert!(
        !english.contains("rewind a turn") && !english.contains("rewind turn"),
        "HomeQuickRestore describes /restore as rewinding a turn: {english}"
    );
}

#[test]
fn route_and_provider_picker_strings_are_translated_in_complete_locales() {
    // High-visibility model/provider empty states and footers must not
    // leak English through the fallback chain in complete packs.
    let ids = [
        MessageId::PickerActionMove,
        MessageId::PickerActionSwitch,
        MessageId::PickerActionApply,
        MessageId::PickerActionAssignRoute,
        MessageId::FleetRoutePickUnavailable,
        MessageId::FleetRouteSaved,
        MessageId::FleetRouteInherited,
        MessageId::FleetRouteNotInCatalog,
        MessageId::StatusFleetDrifted,
        MessageId::StatusModelNotInRoster,
        MessageId::PickerActionSetStartupDefault,
        MessageId::PickerActionCancel,
        MessageId::PickerActionClear,
        MessageId::PickerActionClearSearch,
        MessageId::PickerActionBrowseAll,
        MessageId::PickerActionCustom,
        MessageId::PickerActionModels,
        MessageId::PickerActionConfigured,
        MessageId::RouteNoModels,
        MessageId::RouteNoModelMatch,
        MessageId::ProviderNoMatchesTitle,
        MessageId::ProviderNoMatchesHint,
        MessageId::ProviderNoConfiguredTitle,
        MessageId::ProviderNoConfiguredHint,
        MessageId::ProviderNoCatalogModels,
        MessageId::ProviderCustomFormBaseUrl,
        MessageId::ProviderCustomFormModel,
        MessageId::ConfigHintProviderUrl,
        MessageId::SessionsOpenedHistory,
        MessageId::SessionsTimeJustNow,
    ];
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        for id in ids {
            let localized = tr(*locale, id);
            assert!(!localized.is_empty(), "{} empty for {id:?}", locale.tag());
            // Catalan "models" is the correct translation of the English
            // picker action — the words coincide. Every other id must
            // differ from English, or the pack is leaking the fallback.
            if matches!((*locale, id), (Locale::Ca, MessageId::PickerActionModels)) {
                continue;
            }
            assert_ne!(
                localized,
                tr(Locale::En, id),
                "{} should translate {id:?}",
                locale.tag()
            );
        }
    }
}

#[test]
fn launch_copy_is_translated_in_complete_locales() {
    let ids = [
        MessageId::ComposerPlaceholder,
        MessageId::ComposerPlaceholderFollowUp,
        MessageId::ComposerPlaceholderSendNow,
        MessageId::ComposerHintQueue,
        MessageId::EmptyStatePrompt,
    ];
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        for id in ids {
            let localized = tr(*locale, id);
            assert!(!localized.is_empty(), "{} empty for {id:?}", locale.tag());
            assert_ne!(
                localized,
                tr(Locale::En, id),
                "{} should translate {id:?}",
                locale.tag()
            );
        }
    }
}

#[test]
fn launch_choice_and_readiness_prose_is_translated_in_complete_locales() {
    let ids = [
        MessageId::LaunchNewSession,
        MessageId::LaunchRecentHeading,
        MessageId::LaunchSeeAllSessions,
        MessageId::LaunchResumeFailed,
        MessageId::LaunchNoticeClaude,
    ];
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        for id in ids {
            let localized = tr(*locale, id);
            assert!(!localized.is_empty(), "{} empty for {id:?}", locale.tag());
            assert_ne!(
                localized,
                tr(Locale::En, id),
                "{} should translate {id:?}",
                locale.tag()
            );
        }
    }
}

#[test]
fn kimi_import_and_new_mcp_recommendations_have_complete_locale_parity() {
    let ids = [
        MessageId::McpRecommendedUnknownId,
        MessageId::McpRecommendationsHeading,
        MessageId::McpRecommendationsSafety,
        MessageId::McpCatalogHeading,
        MessageId::McpCatalogShown,
        MessageId::McpCatalogNoMatch,
        MessageId::McpCatalogNoSignIn,
        MessageId::McpCatalogSignIn,
        MessageId::McpCatalogToken,
        MessageId::McpCatalogChecked,
        MessageId::McpCatalogNotChecked,
        MessageId::McpCatalogAdded,
        MessageId::McpCatalogAlreadyAdded,
        MessageId::McpCatalogTokenNext,
        MessageId::McpCatalogTokenPrefix,
        MessageId::McpRecommendationChrome,
        MessageId::McpRecommendationPlaywright,
        MessageId::McpRecommendationContainerUse,
        MessageId::PluginKimiUsage,
        MessageId::PluginKimiManagedRootHeading,
        MessageId::PluginKimiNoneFound,
        MessageId::PluginKimiLicenseUnspecified,
        MessageId::PluginKimiApplicable,
        MessageId::PluginKimiNotApplicable,
        MessageId::PluginKimiCandidateSummary,
        MessageId::PluginKimiCandidateDetails,
        MessageId::PluginKimiRejectedHeading,
        MessageId::PluginKimiInspectionFooter,
        MessageId::PluginKimiCandidateMissing,
        MessageId::PluginKimiCandidateChanged,
        MessageId::PluginKimiHomeMissing,
        MessageId::PluginKimiRootInspectFailed,
        MessageId::PluginKimiRootMustBeDirectory,
        MessageId::PluginKimiRootCanonicalizeFailed,
        MessageId::PluginKimiRootListFailed,
        MessageId::PluginKimiEntryReadFailed,
        MessageId::PluginKimiEntryLimit,
        MessageId::PluginKimiEntryInspectFailed,
        MessageId::PluginKimiEntryLinksRefused,
        MessageId::PluginKimiEntryOutsideRoot,
        MessageId::PluginKimiEntryCanonicalizeFailed,
        MessageId::PluginKimiManifestUnreadable,
        MessageId::PluginKimiManifestMustBeFile,
        MessageId::PluginKimiManifestInvalid,
        MessageId::PluginKimiDirectoryNameMismatch,
        MessageId::PluginKimiHashUnavailable,
        MessageId::PluginKimiRollbackDestinationMissing,
        MessageId::PluginKimiMismatchRemoved,
        MessageId::PluginKimiMismatchRollbackFailed,
        MessageId::PluginKimiUserPluginDirectory,
        MessageId::PluginKimiMarketplaceZipUnsupported,
        MessageId::PluginKimiMarketplaceRemoteUnsupported,
        MessageId::PluginKimiMarketplaceGzipTarball,
    ];
    let english = raw_locale_messages(Locale::En);
    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for id in ids {
            let key = format!("{id:?}");
            let english_value = english
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English pack is missing {key}"));
            let translated = pack
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
            if *locale != Locale::En {
                assert_ne!(
                    translated,
                    english_value,
                    "{} must translate {key} instead of copying English",
                    locale.tag()
                );
            }
        }
    }
}

#[test]
fn extensions_modal_has_complete_translated_placeholder_parity() {
    let english = raw_locale_messages(Locale::En);
    let keys = english
        .keys()
        .filter(|key| key.starts_with("Extensions"))
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        keys.len(),
        103,
        "the complete extensions locale set changed"
    );

    let prose_keys = [
        "ExtensionsMcpEmpty",
        "ExtensionsMcpBrowse",
        "ExtensionsMarketplaceUnavailable",
        "ExtensionsMcpNotInspected",
        "ExtensionsMcpNotConnectedYet",
        "ExtensionsMcpRefresh",
        "ExtensionsNoItems",
        "ExtensionsNoMatches",
        "ExtensionsProductChromeDescription",
        "ExtensionsProductPlaywrightDescription",
        // The sentence that replaced the word "untrusted" is the most
        // load-bearing prose on the panel: a pack that ships it in
        // English has not localized the one row a person gets stuck on.
        "ExtensionsReviewExplainer",
    ];
    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for key in &keys {
            let english_value = english
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English {key} must be a string"));
            let translated = pack
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing raw key {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
        }
        if *locale != Locale::En {
            for key in prose_keys {
                assert_ne!(
                    pack.get(key),
                    english.get(key),
                    "{} copied English prose for {key}",
                    locale.tag()
                );
            }
        }
    }
}

#[test]
fn tool_receipt_strings_have_complete_locale_parity() {
    let ids = [
        MessageId::ToolReceiptDone,
        MessageId::ToolReceiptLinesSingular,
        MessageId::ToolReceiptLinesPlural,
    ];
    let english = raw_locale_messages(Locale::En);
    for locale in Locale::shipped_complete() {
        let pack = raw_locale_messages(*locale);
        for id in ids {
            let key = format!("{id:?}");
            let english_value = english
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English pack is missing {key}"));
            let translated = pack
                .get(&key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing {key}", locale.tag()));
            assert_eq!(
                message_placeholders(translated),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
            if *locale != Locale::En {
                assert_ne!(
                    translated,
                    english_value,
                    "{} must translate {key} instead of copying English",
                    locale.tag()
                );
            }
        }
    }
}

#[test]
fn mode_picker_strings_are_translated_in_non_english_locales() {
    // The mode hints are full sentences; every shipped non-English locale
    // must provide a real translation rather than leaking the English
    // string through the fallback chain.
    let sentences = [MessageId::AppModeAgentHint, MessageId::AppModePlanHint];
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        for id in sentences {
            let localized = tr(*locale, id);
            assert!(!localized.is_empty(), "{} empty for {id:?}", locale.tag());
            assert_ne!(
                localized,
                tr(Locale::En, id),
                "{} should translate {id:?}",
                locale.tag()
            );
        }
    }
}

/// Upstream rewired Alt+P/Alt+A to jump to Plan/Work and Alt+Y to request
/// Full Access as a legacy alias, renamed the rail UI to the workbar, and
/// reworded uk "крок" (step) to "хід/ходу" (turn) wherever the English
/// counterpart says "turn", but many shipped non-English packs still
/// described the deleted Plan / Work / Operate alternate-jump, the removed
/// rail panel, and the conflated turn/step wording.
/// en.json is the source of truth for every key: keys whose English value
/// still says "workbar" must use the pack's workbar term, while keys whose
/// English value now talks about a dashed reasoning line or side
/// placements must follow that meaning instead.
#[test]
fn stale_mode_jump_and_rail_copy_is_swept_from_non_english_locales() {
    let swept_keys = [
        "KbFocusSidebar",
        "ConfigChoiceDetailPlacementOff",
        "ConfigChoiceDetailRailTasks",
        "ConfigChoiceDetailRailAgents",
        "ConfigChoiceDetailRailContext",
        "ConfigChoiceDetailThinkingHighlightOff",
        "ConfigHintWorkSurfacePlacement",
        "ConfigHintRailPanel",
        "ConfigHintThinkingHighlight",
    ];
    let english = raw_locale_messages(Locale::En);
    for locale in Locale::shipped_complete() {
        if *locale == Locale::En {
            continue;
        }
        let pack = raw_locale_messages(*locale);

        // (a) The deleted Plan / Work / Operate alternate-jump description
        // must not survive in any pack, in translated form either.
        let localized = pack
            .get("KbAltJumpPlanAgentYolo")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("{} is missing KbAltJumpPlanAgentYolo", locale.tag()));
        assert!(
            !localized.is_empty(),
            "{} empty for KbAltJumpPlanAgentYolo",
            locale.tag()
        );
        let english_jump = english
            .get("KbAltJumpPlanAgentYolo")
            .and_then(serde_json::Value::as_str)
            .unwrap();
        assert_ne!(
            localized,
            english_jump,
            "{} should translate KbAltJumpPlanAgentYolo",
            locale.tag()
        );
        // Placeholders must match en (en carries none in this key today,
        // so every pack value must be placeholder-free here as well).
        assert_eq!(
            message_placeholders(localized),
            message_placeholders(english_jump),
            "{} changed placeholders for KbAltJumpPlanAgentYolo",
            locale.tag()
        );
        let squeezed: String = localized.chars().filter(|c| !c.is_whitespace()).collect();
        let stale_jump_marker = squeezed.contains("Plan/Work/Operate")
            || squeezed.contains("Plan-/Work-/Operate")
            || squeezed.contains("계획/실행/운영");
        assert!(
            !stale_jump_marker,
            "{} still describes the deleted Plan / Work / Operate alternate-jump: {localized}",
            locale.tag()
        );
        // A regression that re-adds only one stale mode (e.g. "Operate")
        // must not slip past the full-sequence check above. Verified
        // against all shipped packs: no current value mentions these
        // words in this key.
        let squeezed_lower = squeezed.to_lowercase();
        assert!(
            !squeezed_lower.contains("operate"),
            "{} still mentions the deleted Operate alternate-jump mode: {localized}",
            locale.tag()
        );
        if locale.tag() == "ko" {
            assert!(
                !squeezed.contains("운영"),
                "ko still mentions the deleted 운영 alternate-jump mode: {localized}"
            );
        }

        // (b) No rail-word residue may remain in the swept workbar keys.
        let rail_markers: &[&str] = match locale.tag() {
            "ca" | "fr" | "de" => &["rail"],
            "es-419" => &["riel"],
            "hi" => &["रेल"],
            // "rel" catches the local rail rendering, "rail" the English
            // loanword (e.g. "panel rail") that survived the sweep once.
            "id" => &["rel", "rail"],
            "ja" => &["レール"],
            "ko" => &["레일"],
            "pt-BR" => &["trilho"],
            "ru" | "uk" => &["рейк"],
            "vi" => &["ray"],
            "zh-Hans" => &["轨道"],
            "zh-Hant" => &["軌道"],
            other => panic!("add rail markers for shipped locale {other}"),
        };
        for key in swept_keys {
            let value = pack
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("{} is missing {key}", locale.tag()));
            let english_value = english
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("English pack is missing {key}"));
            assert_eq!(
                message_placeholders(value),
                message_placeholders(english_value),
                "{} changed placeholders for {key}",
                locale.tag()
            );
            let lowered = value.to_lowercase();
            for marker in rail_markers {
                assert!(
                    !lowered.contains(marker),
                    "{} still uses rail wording {:?} in {key}: {value}",
                    locale.tag(),
                    marker
                );
            }
        }

        // (c) The uk turn/step sweep: a key whose English counterpart says
        // "turn" must keep the established "ходу" form, not the stale
        // "крок" (step).
        if *locale == Locale::Uk {
            let key = "CmdTurnInspectDescription";
            let value = pack
                .get(key)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_else(|| panic!("uk is missing {key}"));
            assert!(
                value.contains("ходу"),
                "uk lost the turn wording (ходу) in {key}: {value}"
            );
            assert!(
                !value.contains("крок"),
                "uk still says крок (step) where en says turn in {key}: {value}"
            );
        }
    }
}

#[test]
fn zh_hant_hotbar_command_and_keybinding_strings_are_native() {
    for id in [
        MessageId::CmdHotbarDescription,
        MessageId::KbJumpPlanAgentYolo,
        MessageId::KbAltJumpPlanAgentYolo,
    ] {
        let localized = tr(Locale::ZhHant, id);
        assert!(!localized.is_empty(), "zh-Hant empty for {id:?}");
        assert_ne!(
            localized,
            tr(Locale::En, id),
            "zh-Hant should translate {id:?}"
        );
    }
}

#[test]
fn unsupported_locale_falls_back_to_english() {
    assert_eq!(
        resolve_locale_with_env("ar", |_| None),
        Locale::En,
        "Arabic is planned for QA but not shipped in the v0.7.6 core pack"
    );
}

#[test]
fn provider_description_is_present_for_all_locales() {
    for locale in Locale::shipped_complete() {
        let description = tr(*locale, MessageId::CmdProviderDescription);
        assert!(
            !description.is_empty(),
            "{} provider description should not be empty",
            locale.tag()
        );
        assert!(
            !description.contains("codewhale |"),
            "{} provider description should not name codewhale as a backend: {description}",
            locale.tag()
        );
    }
}

#[test]
fn width_truncation_handles_cjk_rtl_indic_and_latin_samples() {
    let samples = [
        ("zh-Hans", "输入以筛选配置"),
        ("ar", "تصفية الإعدادات"),
        ("hi", "सेटिंग खोजें"),
        ("pt-BR", "configurações filtradas"),
    ];

    for (tag, sample) in samples {
        let truncated = truncate_to_width(sample, 12);
        assert!(
            truncated.width() <= 12,
            "{tag} sample overflowed: {truncated:?}"
        );
    }
}

#[test]
fn planned_script_samples_render_in_narrow_terminal_buffer() {
    let samples = [
        ("CJK", "输入以筛选配置"),
        ("RTL", "تصفية الإعدادات"),
        ("Indic", "सेटिंग खोजें"),
        ("Latin Global South", "configurações filtradas"),
    ];

    for (label, sample) in samples {
        let area = Rect::new(0, 0, 18, 4);
        let mut buf = Buffer::empty(area);
        Paragraph::new(sample)
            .wrap(Wrap { trim: false })
            .render(area, &mut buf);
        let dump = buffer_text(&buf, area);

        assert!(
            dump.chars().any(|ch| !ch.is_whitespace()),
            "{label} sample produced an empty render"
        );
    }
}

fn buffer_text(buf: &Buffer, area: Rect) -> String {
    let mut out = String::new();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn visible_row_text(buf: &Buffer, area: Rect, y: u16) -> String {
    let mut out = String::new();
    let mut skip_cells = 0usize;
    for x in area.left()..area.right() {
        if skip_cells > 0 {
            skip_cells -= 1;
            continue;
        }
        let symbol = buf[(x, y)].symbol();
        out.push_str(symbol);
        skip_cells = UnicodeWidthStr::width(symbol).saturating_sub(1);
    }
    out
}

// --- Unicode / CJK / terminal-width QA (issue #3488) -------------------
// `truncate_to_width` is the localization-layer truncation helper. These
// verify it clips by display width (never byte/char count), preserves
// semantic prefixes, never splits a grapheme cluster, and that mixed
// English/CJK rows wrap inside a narrow (40-col) and medium (80-col)
// terminal buffer without overflowing the column.

#[test]
fn truncate_to_width_clips_cjk_by_display_width_and_keeps_prefix_intact() {
    // Each Han glyph is two columns. A 12-column budget fits the six-glyph
    // title exactly, so no truncation/ellipsis happens and the prefix survives.
    let title = "项目报告结果"; // 12 columns
    assert_eq!(truncate_to_width(title, 12), title);

    // Oversized: clip on a whole-glyph boundary, append the ellipsis, and
    // stay within the budget by display width.
    let out = truncate_to_width("数据库迁移任务结果", 7); // 10 glyphs = 20 cols
    assert!(
        UnicodeWidthStr::width(out.as_str()) <= 7,
        "{out:?} overflowed"
    );
    assert!(out.ends_with('…'), "expected ellipsis, got {out:?}");
    assert!(!out.contains('\u{FFFD}'), "split a wide glyph: {out:?}");
    // The kept body is whole wide glyphs (each two columns) — never a half cell.
    let body = out.strip_suffix('…').unwrap_or(&out);
    assert!(
        body.chars()
            .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
            .sum::<usize>()
            <= 6,
        "body exceeded budget-minus-ellipsis: {out:?}"
    );

    // A semantic ASCII prefix (e.g. a status verb) survives when it fits.
    let row = "running 数据库迁移任务结果预览测试";
    let out = truncate_to_width(row, 16);
    assert!(
        out.starts_with("running"),
        "semantic prefix dropped: {out:?}"
    );
    assert!(UnicodeWidthStr::width(out.as_str()) <= 16);
    assert!(!out.contains('\u{FFFD}'));
}

#[test]
fn truncate_to_width_never_splits_combining_marks_or_emoji() {
    // Combining mark (U+0301) and ZWJ are zero-width; they must not be
    // counted as columns and must never be cut mid-cluster into U+FFFD.
    let cafe = "cafe\u{0301}"; // "café", 4 columns
    assert_eq!(truncate_to_width(cafe, 10), cafe);
    let out = truncate_to_width("cafe\u{0301} overflow here", 6);
    assert!(UnicodeWidthStr::width(out.as_str()) <= 6);
    assert!(!out.contains('\u{FFFD}'));

    // Emoji is two columns; truncation lands on a cluster boundary.
    let out = truncate_to_width("\u{1F433}\u{1F433}\u{1F433} whales everywhere", 5);
    assert!(UnicodeWidthStr::width(out.as_str()) <= 5);
    assert!(!out.contains('\u{FFFD}'));
}

#[test]
fn narrow_and_medium_terminal_wraps_mixed_width_rows_without_overflow() {
    // Issue #3488 acceptance: at a 40-col (narrow, macOS-Terminal-like) and
    // 80-col (medium) terminal, mixed English/CJK task titles and transcript
    // lines must (a) truncate to the column by display width, and (b) wrap
    // inside the buffer so no rendered row exceeds the terminal width.
    let fixtures = [
        "Task: 数据库迁移任务 — verify provider routing for issue #3488",
        "抹香鲸 is running codex/issue-3439-zhipu-glm-fixture @ issue-3439",
        "满員電車🫠 — full-width punctuation：『』【】 mixes with ASCII ids",
    ];

    for width in [40usize, 80] {
        // (a) The truncation helper clips by display width.
        for fixture in fixtures {
            let out = truncate_to_width(fixture, width);
            assert!(
                UnicodeWidthStr::width(out.as_str()) <= width,
                "width={width}: truncated row overflowed: {out:?}"
            );
            assert!(
                !out.contains('\u{FFFD}'),
                "width={width}: split a glyph: {out:?}"
            );
        }

        // (b) Wrapping the full mixed-width line inside a buffer of `width`
        // columns never lets a rendered row exceed the terminal width.
        for fixture in fixtures {
            let area = Rect::new(0, 0, width as u16, 6);
            let mut buf = Buffer::empty(area);
            Paragraph::new(fixture)
                .wrap(Wrap { trim: false })
                .render(area, &mut buf);
            let mut saw_text = false;
            for (row_idx, y) in (area.top()..area.bottom()).enumerate() {
                let row = visible_row_text(&buf, area, y);
                let trimmed = row.trim_end_matches('\u{0}').trim_end();
                assert!(
                    UnicodeWidthStr::width(trimmed) <= width,
                    "width={width} row {row_idx}: wrapped row overflowed ({} cols): {trimmed:?}",
                    UnicodeWidthStr::width(trimmed)
                );
                saw_text |= trimmed.chars().any(|ch| !ch.is_whitespace());
            }
            assert!(
                saw_text,
                "width={width}: mixed fixture produced an empty render"
            );
        }
    }
}

// --- Cyrillic script fixtures (ru/uk, #3092 / #4791) -------------------
// Russian and Ukrainian share the Cyrillic script but are different
// languages. These fixtures lock the failure modes seen in real
// machine-translated packs: Russian-only letters (ы/э/ъ) leaking into
// the Ukrainian pack, Ukrainian-only letters (і/ї/є/ґ) leaking into the
// Russian pack, untranslated English prose hiding behind the fallback,
// and one pack copied into the other.

fn has_cyrillic(value: &str) -> bool {
    value
        .chars()
        .any(|ch| ('\u{0400}'..='\u{04FF}').contains(&ch))
}

fn has_devanagari(value: &str) -> bool {
    value
        .chars()
        .any(|ch| ('\u{0900}'..='\u{097F}').contains(&ch))
}

/// Latin words remaining after the exempt categories are stripped:
/// `code spans`, {placeholders}, URLs, slash commands, env-style
/// ALL-CAPS tokens, and the product-term allowlist from
/// `locales/AGENTS.md`. Anything left over in a Cyrillic or Devanagari
/// string is mixed-language copy.
fn latin_words_in_translated_copy(value: &str) -> Vec<String> {
    const ALLOWED: &[&str] = &[
        "codewhale",
        "deepseek",
        "fleet",
        "plan",
        "act",
        "operate",
        "ask",
        "auto",
        "review",
        "full",
        "access",
        "enter",
        "esc",
        "alt",
        "ctrl",
        "shift",
        "tab",
        "space",
        "backspace",
        "delete",
        "api",
        "json",
        "toml",
        "yaml",
        "yml",
        "tui",
        "ci",
        "cd",
        "mcp",
        "url",
        "uri",
        "dns",
        "ssh",
        "http",
        "https",
        "git",
        "github",
        "gitee",
        "openai",
        "anthropic",
        "gemini",
        "kimi",
        "codex",
        "claude",
        "vllm",
        "ollama",
        "sglang",
        "npm",
        "rust",
        "cargo",
        "linux",
        "macos",
        "windows",
        "id",
        "ok",
        "true",
        "false",
        "utf",
        "ascii",
        "cli",
        "ui",
        "md",
        "ai",
        "llm",
        "gpt",
        "faq",
        "docs",
        "admin",
        "oauth",
        "ssl",
        "tls",
        "jwt",
        "svg",
        "png",
        "wasm",
        "app",
        "slash",
        "skill",
        "plugin",
        "shell",
    ];
    let mut scrubbed = String::with_capacity(value.len());
    let mut chars = value.chars();
    let mut in_backtick = false;
    let mut in_brace = false;
    for ch in chars.by_ref() {
        match ch {
            '`' => in_backtick = !in_backtick,
            '{' if !in_backtick => in_brace = true,
            '}' if in_brace => in_brace = false,
            _ if !in_backtick && !in_brace => scrubbed.push(ch),
            _ => {}
        }
    }
    scrubbed
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '/')
        .filter(|token| token.len() >= 2)
        .filter(|token| !token.contains('/') && !token.contains("://"))
        .filter(|token| token.is_ascii())
        .filter(|token| !token.chars().any(|c| c.is_ascii_digit()))
        .filter(|token| !token.chars().all(|c| c.is_ascii_uppercase()))
        .filter(|token| !ALLOWED.contains(&token.to_ascii_lowercase().as_str()))
        .map(str::to_string)
        .collect()
}

/// High-visibility chrome where mixed-language copy is most visible.
const SCRIPT_FIXTURE_IDS: &[MessageId] = &[
    MessageId::ComposerPlaceholder,
    MessageId::HistorySearchTitle,
    MessageId::HistorySearchPlaceholder,
    MessageId::StatusPickerTitle,
    MessageId::StatusPickerInstruction,
    MessageId::CommandPaletteTitle,
    MessageId::AppModeAgentHint,
    MessageId::AppModePlanHint,
    MessageId::RouteNoModels,
    MessageId::ProviderNoMatchesTitle,
    MessageId::SessionsOpenedHistory,
];

#[test]
fn cyrillic_packs_have_script_purity_and_no_mixed_language_fixtures() {
    for locale in [Locale::Ru, Locale::Uk] {
        let messages = raw_locale_messages(locale);
        let total = messages.len();
        let with_cyrillic = messages
            .values()
            .filter(|v| v.as_str().is_some_and(has_cyrillic))
            .count();
        assert!(
            with_cyrillic * 100 >= total * 85,
            "{}: only {with_cyrillic}/{total} values contain Cyrillic — pack looks under-translated",
            locale.tag()
        );
        for (key, value) in &messages {
            let Some(value) = value.as_str() else {
                continue;
            };
            if locale == Locale::Uk {
                assert!(
                    !value.chars().any(|c| "ыэъЫЭЪ".contains(c)),
                    "uk {key} contains a Russian-only letter: {value}"
                );
            } else {
                assert!(
                    !value.chars().any(|c| "іІїЇєЄґҐ".contains(c)),
                    "ru {key} contains a Ukrainian-only letter: {value}"
                );
            }
        }
        for id in SCRIPT_FIXTURE_IDS {
            let value = tr(locale, *id);
            assert!(
                has_cyrillic(&value),
                "{} {id:?} fixture has no Cyrillic: {value}",
                locale.tag()
            );
            let leaked = latin_words_in_translated_copy(&value);
            assert!(
                leaked.is_empty(),
                "{} {id:?} mixes Latin prose into Cyrillic copy: {leaked:?} in {value}",
                locale.tag()
            );
        }
    }
    // The two packs are translations of the same source, not copies of
    // each other: sentence-length fixtures must differ between ru and uk.
    for id in [
        MessageId::ComposerPlaceholder,
        MessageId::StatusPickerInstruction,
        MessageId::AppModeAgentHint,
        MessageId::AppModePlanHint,
        MessageId::ProviderNoMatchesTitle,
    ] {
        assert_ne!(
            tr(Locale::Ru, id),
            tr(Locale::Uk, id),
            "ru and uk share an identical sentence for {id:?} — one pack was copied from the other"
        );
    }
}

#[test]
fn hindi_pack_uses_devanagari_for_prose_fixtures() {
    let messages = raw_locale_messages(Locale::Hi);
    let total = messages.len();
    let with_devanagari = messages
        .values()
        .filter(|v| v.as_str().is_some_and(has_devanagari))
        .count();
    assert!(
        with_devanagari * 100 >= total * 80,
        "hi: only {with_devanagari}/{total} values contain Devanagari — pack looks under-translated"
    );
    for id in SCRIPT_FIXTURE_IDS {
        let value = tr(Locale::Hi, *id);
        assert!(
            has_devanagari(&value),
            "hi {id:?} fixture has no Devanagari: {value}"
        );
        let leaked = latin_words_in_translated_copy(&value);
        assert!(
            leaked.is_empty(),
            "hi {id:?} mixes Latin prose into Devanagari copy: {leaked:?} in {value}"
        );
    }
}

#[test]
fn no_shipped_locale_renders_a_missing_message_marker() {
    // rust_i18n falls back to en for absent keys, so a "{MessageId}"
    // debug string in the UI would mean the fallback chain itself broke.
    for locale in Locale::shipped() {
        assert!(
            missing_message_ids(*locale).is_empty(),
            "{} renders raw message ids (missing-marker UI)",
            locale.tag()
        );
    }
}

// --- Devanagari grapheme safety (#4790 spike) --------------------------

#[test]
fn truncate_to_width_never_splits_devanagari_clusters() {
    // क्ष is क + ् + ष — a single cluster. A budget landing inside it
    // must drop the whole cluster; a dangling virama (U+094D) renders as
    // visibly broken shaping (क् instead of a conjunct).
    let conjuncts = "क्षत्रिय ज्ञान श्रृंखला प्रत्यक्ष";
    for budget in [1usize, 2, 3, 5, 7, 40, 60, 80] {
        let out = truncate_to_width(conjuncts, budget);
        assert!(
            UnicodeWidthStr::width(out.as_str()) <= budget,
            "budget={budget}: overflowed: {out:?}"
        );
        assert!(!out.contains('\u{FFFD}'), "budget={budget}: {out:?}");
        let body = out.strip_suffix('…').unwrap_or(&out);
        assert!(
            !body.ends_with('\u{094D}'),
            "budget={budget}: dangling virama: {out:?}"
        );
        assert!(
            !body.ends_with('\u{200D}'),
            "budget={budget}: dangling ZWJ: {out:?}"
        );
        if let Some(last) = body.chars().last() {
            let cp = last as u32;
            let combining = (0x0900..=0x0903).contains(&cp) || (0x093A..=0x094F).contains(&cp);
            assert!(
                !combining,
                "budget={budget}: trailing combining mark: {out:?}"
            );
        }
    }
}

#[test]
fn cyrillic_latin_extended_and_devanagari_rows_wrap_within_terminal_columns() {
    // Width/grapheme QA for the v0.9.2 scripts at narrow (40), medium
    // (60), and standard (80) terminal columns: truncation clips by
    // display width and wrapped rows never overflow the buffer.
    let fixtures = [
        (
            "ru",
            "Задача: миграция базы данных — проверка маршрутизации провайдера #3092",
        ),
        (
            "uk",
            "Завдання: міграція бази даних — перевірка маршрутизації провайдера #4791",
        ),
        (
            "de",
            "Aufgabe: Datenbankmigration — Anbieter-Routing für #4788 prüfen",
        ),
        (
            "fr",
            "Tâche : migration de la base — vérifier le routage fournisseur #4788",
        ),
        (
            "ca",
            "Tasca: migració de la base de dades — comprovar l'encaminament #4788",
        ),
        (
            "id",
            "Tugas: migrasi basis data — periksa perutean penyedia untuk #4789",
        ),
        ("hi", "कार्य: डेटाबेस माइग्रेशन — प्रदाता रूटिंग की जांच करें #4790"),
    ];

    for width in [40usize, 60, 80] {
        for (tag, fixture) in fixtures {
            let out = truncate_to_width(fixture, width);
            assert!(
                UnicodeWidthStr::width(out.as_str()) <= width,
                "{tag} width={width}: truncated row overflowed: {out:?}"
            );
            assert!(
                !out.contains('\u{FFFD}'),
                "{tag} width={width}: split a glyph: {out:?}"
            );

            let area = Rect::new(0, 0, width as u16, 6);
            let mut buf = Buffer::empty(area);
            Paragraph::new(fixture)
                .wrap(Wrap { trim: false })
                .render(area, &mut buf);
            let mut saw_text = false;
            for (row_idx, y) in (area.top()..area.bottom()).enumerate() {
                let row = visible_row_text(&buf, area, y);
                let trimmed = row.trim_end_matches('\u{0}').trim_end();
                assert!(
                    UnicodeWidthStr::width(trimmed) <= width,
                    "{tag} width={width} row {row_idx}: wrapped row overflowed ({} cols): {trimmed:?}",
                    UnicodeWidthStr::width(trimmed)
                );
                saw_text |= trimmed.chars().any(|ch| !ch.is_whitespace());
            }
            assert!(
                saw_text,
                "{tag} width={width}: fixture produced an empty render"
            );
        }
    }
}

#[test]
fn config_action_verbs_never_duplicate_enter_key_and_telemetry_avoids_repo_path() {
    let new_keys = [
        MessageId::ConfigHintTheme,
        MessageId::ConfigHintLocale,
        MessageId::ConfigLabelThinkingDefaultExpanded,
        MessageId::ConfigLabelThinkingPreviewLines,
        MessageId::ConfigLabelHelpExpandGroups,
        MessageId::ConfigLabelPinLastPrompt,
        MessageId::ConfigLabelRailPanel,
        MessageId::ConfigLabelContextWindow,
        MessageId::ConfigLabelEffectiveContextWindow,
        MessageId::ConfigLabelExternalCredentialsCodex,
        MessageId::ConfigLabelExternalCredentialsXai,
    ];
    for locale in Locale::shipped() {
        for id in [
            MessageId::ConfigActionEdit,
            MessageId::ConfigActionChoose,
            MessageId::ConfigActionToggle,
        ] {
            let text = tr(*locale, id);
            assert!(
                !text.contains("Enter"),
                "{} {:?} still duplicates Enter: {text:?}",
                locale.tag(),
                id
            );
            let footer = format!("Enter {text}");
            assert!(!footer.contains("Enter Enter"), "{footer:?}");
        }
        let notice = tr(*locale, MessageId::TelemetryNoticeDefaultOn);
        assert!(
            !notice.contains("docs/TELEMETRY.md"),
            "{} still links repo-relative docs/TELEMETRY.md",
            locale.tag()
        );
        assert!(
            notice.contains("codewhale config telemetry"),
            "{} missing codewhale config telemetry",
            locale.tag()
        );
        for id in new_keys {
            assert!(
                !tr(*locale, id).trim().is_empty(),
                "{} {:?} must be non-empty",
                locale.tag(),
                id
            );
        }
    }
}

#[test]
fn every_message_about_a_missing_connection_names_connect() {
    for locale in Locale::shipped() {
        for id in [
            MessageId::ComposerHintOfflineConnect,
            MessageId::OnboardOfflineNotice,
            MessageId::NoticeConnectModelHint,
            MessageId::NoticeUpdateKeyHint,
            MessageId::NoticeTryProviderHint,
            MessageId::FleetProfileProviderUnconfigured,
            MessageId::FleetModelRowBlockedNotice,
            MessageId::SetupReportNextActionProvider,
            MessageId::AccountSignInClosed,
        ] {
            let text = tr(*locale, id);
            assert!(text.contains("/connect"), "{} {id:?}: {text}", locale.tag());
            assert!(
                !text.contains("F3") && !text.contains("/provider"),
                "{} {id:?}: {text}",
                locale.tag()
            );
        }
    }
}
