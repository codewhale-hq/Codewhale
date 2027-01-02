use super::plugins::plugin_row_state;
use super::*;
use codewhale_engine::mcp::McpRecoveryKind;

#[test]
fn passive_rows_open_details_without_recovery_or_mutation() {
    let mut view = view_on_item(ExtensionAction::Status {
        label: "connected".into(),
    });
    let ViewAction::Emit(ViewEvent::OpenTextPager { title, content }) = view.activate_selected()
    else {
        panic!("a passive inventory row must have useful details");
    };
    assert_eq!(title, "row");
    assert!(content.contains("state"));
    assert!(view.pending_remove.is_none());
}

fn observed_row(
    name: &str,
    enabled: bool,
    connected: bool,
    error: Option<&str>,
    auth_required: bool,
) -> codewhale_engine::mcp::McpServerSnapshot {
    codewhale_engine::mcp::McpServerSnapshot {
        name: name.into(),
        enabled,
        required: false,
        transport: "stdio".into(),
        command_or_url: format!("{name}-mcp"),
        connect_timeout: 5,
        execute_timeout: 5,
        read_timeout: 5,
        connected,
        error: error.map(str::to_string),
        auth_required,
        capability_metadata: if connected {
            codewhale_engine::mcp::McpServerCapabilityMetadata::LegacyFallback
        } else {
            codewhale_engine::mcp::McpServerCapabilityMetadata::NotObserved
        },
        tools: Vec::new(),
        resources: Vec::new(),
        prompts: Vec::new(),
    }
}

/// The founder's Extensions > MCP screen listed eight servers under
/// "Needs attention", six of them "reconnect · configured". Each row now
/// reads the state the engine's pool actually has, offers the action
/// that state needs, and only broken or waiting rows need attention.
#[test]
fn mcp_rows_show_real_state_with_the_action_that_state_needs() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let registry = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
        .registry_for_workspace(root.path());
    let mut app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(root.path()),
        &codewhale_runtime::config::Config::default(),
        registry,
    );
    app.mcp_config_path = root.path().join("mcp.json");
    std::fs::write(
        &app.mcp_config_path,
        r#"{"servers":{
                "github":{"command":"github-mcp"},
                "playwright":{"command":"npx"},
                "stripe":{"url":"https://mcp.stripe.com"},
                "aws":{"command":"uvx"},
                "linear":{"url":"https://mcp.linear.app/mcp","disabled":true,"enabled":false},
                "chrome-devtools":{"command":"npx"}
            }}"#,
    )
    .unwrap();
    app.mcp_snapshot = Some(codewhale_engine::mcp::McpManagerSnapshot {
        config_path: app.mcp_config_path.clone(),
        config_exists: true,
        reload_required: false,
        servers: vec![
            observed_row("github", true, true, None, false),
            // Lazy boot never started it.
            observed_row("playwright", true, false, None, false),
            observed_row("stripe", true, false, Some("HTTP 401 Unauthorized"), true),
            observed_row(
                "aws",
                true,
                false,
                Some("MCP server 'aws' rejected initialize (command `uvx`): -32602"),
                false,
            ),
            // Disabled in the file since this snapshot was taken.
            observed_row("linear", true, false, None, false),
            observed_row("chrome-devtools", true, false, None, false),
        ],
    });
    app.mcp_retries.push(crate::tui::app::PendingMcpRetry {
        server: "chrome-devtools".into(),
        queued: true,
        result: std::sync::Arc::new(std::sync::Mutex::new(None)),
    });

    let model = mcp_model(&app, Locale::En);
    let row = |name: &str| {
        model
            .groups
            .iter()
            .flat_map(|group| {
                group
                    .items
                    .iter()
                    .map(move |item| (group.id.as_str(), item))
            })
            .find(|(_, item)| item.id == name)
            .unwrap_or_else(|| panic!("row {name}"))
    };
    let command = |item: &ExtensionItem| {
        item.action
            .as_ref()
            .and_then(ExtensionAction::command)
            .map(str::to_string)
    };

    let (group, github) = row("github");
    assert_eq!((group, github.state.as_str()), ("servers", "connected"));
    assert_eq!(command(github), None);

    // Lazy boot has not needed it: the row says so and says what happens
    // next, not "not started" over a row of zero counts.
    let (group, playwright) = row("playwright");
    assert_eq!(
        (group, playwright.state.as_str()),
        ("servers", "not connected")
    );
    assert_eq!(playwright.description, "stdio");
    assert!(
        playwright.detail.ends_with(
            "Not connected in this session yet. Connects when a tool is needed, or connect it now."
        ),
        "{}",
        playwright.detail
    );
    assert!(
        !playwright.detail.contains("tools: 0"),
        "{}",
        playwright.detail
    );
    assert_eq!(playwright.tone, ExtensionTone::Idle);
    assert_eq!(
        command(playwright).as_deref(),
        Some("/mcp retry playwright")
    );
    assert_eq!(
        playwright.action.as_ref().map(ExtensionAction::label),
        Some("connect")
    );

    let (group, stripe) = row("stripe");
    assert_eq!(group, MCP_LOGIN_GROUP_ID);
    assert_eq!(command(stripe).as_deref(), Some("/mcp login stripe"));

    let (group, aws) = row("aws");
    assert_eq!((group, aws.state.as_str()), ("attention", "error"));
    assert_eq!(aws.tone, ExtensionTone::Failure);
    assert!(aws.detail.contains("rejected initialize"), "{}", aws.detail);

    let (group, linear) = row("linear");
    assert_eq!((group, linear.state.as_str()), ("servers", "disabled"));
    assert_eq!(command(linear).as_deref(), Some("/mcp enable linear"));

    let (_, chrome) = row("chrome-devtools");
    assert_eq!(chrome.state, "queued");
    assert_eq!(
        command(chrome),
        None,
        "a pending retry is not offered twice"
    );
}

#[test]
fn empty_mcp_opens_suggestions_without_installing_and_skills_manage_does_not_loop() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let registry = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
        .registry_for_workspace(root.path());
    let app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(root.path()),
        &codewhale_runtime::config::Config::default(),
        registry,
    );
    let model = mcp_model(&app, Locale::En);
    assert_eq!(model.groups.len(), 2);
    assert_eq!(model.groups[0].label, "No MCP servers configured");
    assert_eq!(model.groups[1].label, "Codewhale account");
    let item = &model.groups[0].items[0];
    assert!(item.toggle.is_none() && item.remove.is_none());
    assert!(
        matches!(item.action.as_ref(), Some(ExtensionAction::Command {
            command, disposition: RowActionDisposition::InPlacePager, ..
        }) if command == "/mcp recommendations")
    );
    let skills = skills_model(&app, Locale::En);
    for item in skills.groups.iter().flat_map(|group| &group.items) {
        assert_eq!(
            item.action.as_ref().and_then(ExtensionAction::command),
            Some("/skills manage")
        );
    }
    let mut snapshot = ExtensionsSnapshot::default();
    snapshot.tabs[ExtensionsTab::Mcp.index()] = model;
    let mut view =
        ExtensionsView::from_snapshot_with_locale(snapshot, ExtensionsTab::Mcp, Locale::En);
    assert_eq!(view.selected[ExtensionsTab::Mcp.index()], 1);
    assert!(
        matches!(view.activate_selected(), ViewAction::Emit(ViewEvent::ExecutePanelCommand {
            command, pager_title: Some(_)
        }) if command == "/mcp recommendations")
    );
}

#[test]
fn a_skipped_mcp_server_has_a_row_with_its_reason_and_no_actions() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let registry = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
        .registry_for_workspace(root.path());
    let mut app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(root.path()),
        &codewhale_runtime::config::Config::default(),
        registry,
    );
    app.mcp_config_path = root.path().join("mcp.json");
    std::fs::write(
        &app.mcp_config_path,
        r#"{"servers":{
                "Brave Search":{"command":"npx"},
                "old search":{"command":"npx","disabled":true}
            }}"#,
    )
    .unwrap();

    let model = mcp_model(&app, Locale::En);
    let rows: Vec<_> = model
        .groups
        .iter()
        .filter(|group| group.id != "account")
        .flat_map(|group| {
            group
                .items
                .iter()
                .map(move |item| (group.id.as_str(), item))
        })
        .collect();
    assert_eq!(
        rows.iter()
            .map(|(group, item)| (*group, item.label.as_str(), item.state.as_str(), item.tone))
            .collect::<Vec<_>>(),
        [
            (
                "attention",
                "\"Brave Search\"",
                "rejected",
                ExtensionTone::Failure
            ),
            ("servers", "\"old search\"", "rejected", ExtensionTone::Idle),
        ]
    );
    for (_, item) in &rows {
        assert!(
            item.detail.contains("mcp.json") && item.detail.contains("rename it there"),
            "{}",
            item.detail
        );
        assert!(item.action.is_none() && item.toggle.is_none() && item.remove.is_none());
    }
    let mut snapshot = ExtensionsSnapshot::default();
    snapshot.tabs[ExtensionsTab::Mcp.index()] = model;
    let mut view =
        ExtensionsView::from_snapshot_with_locale(snapshot, ExtensionsTab::Mcp, Locale::En);
    assert!(matches!(
        view.activate_selected(),
        ViewAction::Emit(ViewEvent::OpenTextPager { content, .. })
            if content.contains("rename it there")
    ));
}

/// Tab widths are display cells: a two-cell CJK label measured in chars
/// clipped its own text and let the next tab paint over it, and the hit
/// rect covered the wrong cells.
#[test]
fn wide_tab_labels_get_their_full_cell_width_and_matching_hit_rects() {
    let view = ExtensionsView::from_snapshot_with_locale(
        ExtensionsSnapshot::default(),
        ExtensionsTab::Hooks,
        Locale::ZhHans,
    );
    let area = Rect::new(0, 0, 100, 24);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let tabs = view.hits.borrow().tabs.clone();
    assert_eq!(tabs.len(), ExtensionsTab::ALL.len());
    let mut next_x = tabs[0].0.x;
    for (rect, tab) in tabs {
        let label = tab.label(Locale::ZhHans);
        assert_eq!(
            usize::from(rect.width),
            UnicodeWidthStr::width(label.as_str()) + 2,
            "{tab:?} hit rect must match its painted width"
        );
        assert_eq!(
            rect.x, next_x,
            "{tab:?} must start where the previous tab ended"
        );
        next_x = rect.right();
        // Read the row as a terminal shows it: a wide glyph covers the
        // cell after it.
        let mut painted = String::new();
        let mut x = rect.x;
        while x < rect.right() {
            let symbol = buf[(x, rect.y)].symbol();
            painted.push_str(symbol);
            x += u16::try_from(UnicodeWidthStr::width(symbol).max(1)).unwrap_or(1);
        }
        assert!(
            painted.contains(label.as_str()),
            "{tab:?} label {label:?} clipped: {painted:?}"
        );
    }
}

fn painted_text(buf: &Buffer, area: Rect) -> String {
    let mut text = String::new();
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            text.push_str(buf[(x, y)].symbol());
        }
        text.push('\n');
    }
    text
}

#[test]
fn extensions_screen_is_titled_plugins_with_filter_labels() {
    for (width, height) in [(80, 24), (120, 32)] {
        let view = ExtensionsView::from_snapshot_with_locale(
            ExtensionsSnapshot::default(),
            ExtensionsTab::Plugins,
            Locale::En,
        );
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let text = painted_text(&buf, area);
        assert!(text.contains("Plugins"), "{width}x{height}: {text}");
        for label in [
            "Installed",
            "Marketplace",
            "Skills",
            "Connectors",
            "Hooks",
            "Command",
        ] {
            assert!(
                text.contains(label),
                "{width}x{height} is missing the {label} filter: {text}"
            );
        }
        assert!(!text.contains("Extensions"), "{width}x{height}: {text}");
    }
}

#[test]
fn every_pack_keeps_every_painted_filter_whole_and_the_active_one_in_view() {
    for locale in Locale::shipped_complete() {
        let compact = format!(
            " {} ",
            tr(*locale, MessageId::ExtensionsTabMarketplaceCompact)
        );
        for width in [40u16, 60, 80] {
            for active in ExtensionsTab::ALL {
                let view = ExtensionsView::from_snapshot_with_locale(
                    ExtensionsSnapshot::default(),
                    active,
                    *locale,
                );
                let area = Rect::new(0, 0, width, 24);
                let mut buf = Buffer::empty(area);
                view.render(area, &mut buf);
                let tabs = view.hits.borrow().tabs.clone();
                assert!(
                    tabs.iter().any(|(_, tab)| *tab == active),
                    "{} at {width}: the active {active:?} filter is not painted",
                    locale.tag()
                );
                if width == 80 {
                    assert_eq!(tabs.len(), ExtensionsTab::ALL.len(), "{}", locale.tag());
                }
                for (rect, tab) in tabs {
                    let full = format!(" {} ", tab.label(*locale));
                    let mut painted = String::new();
                    let mut x = rect.x;
                    while x < rect.right() {
                        let symbol = buf[(x, rect.y)].symbol();
                        painted.push_str(symbol);
                        x += u16::try_from(UnicodeWidthStr::width(symbol).max(1)).unwrap_or(1);
                    }
                    assert!(
                        painted == full
                            || (tab == ExtensionsTab::Marketplace && painted == compact),
                        "{} at {width}: {tab:?} is clipped: {painted:?}",
                        locale.tag()
                    );
                    assert!(rect.right() < area.right(), "{} at {width}", locale.tag());
                }
            }
        }
    }
}

#[test]
fn workbench_extension_hover_preserves_selection_and_small_resize_clears_targets() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "enable".into(),
        command: "/plugin enable demo".into(),
        disposition: RowActionDisposition::InPlace,
    });
    let area = Rect::new(0, 0, 80, 24);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let (hit, row) = view.hits.borrow().rows[0];
    let selected = view.selected;
    view.handle_mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: hit.x,
        row: hit.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(view.hovered_row, Some(row));
    assert_eq!(view.selected, selected);
    view.render(area, &mut buf);
    assert_eq!(buf[(hit.right() - 1, hit.y)].bg, palette::SURFACE_ELEVATED);
    let tiny = Rect::new(0, 0, 20, 4);
    view.render(tiny, &mut Buffer::empty(tiny));
    assert!(view.hits.borrow().rows.is_empty());
    assert!(view.hits.borrow().tabs.is_empty());
}

#[test]
fn a_plugin_contributed_server_is_not_mutable_from_this_panel() {
    // The row's name is synthesized and never appears in the config file
    // `/mcp remove` resolves against, so the gesture could only ever 404.
    let owned = BTreeSet::from(["github".to_string(), "playwright".to_string()]);
    assert!(mcp_row_is_mutable(Some(&owned), "github"));
    assert!(!mcp_row_is_mutable(
        Some(&owned),
        "plugin-25-codewhale-account-plugins-codewhale-plugins"
    ));
}

#[test]
fn an_unreadable_config_keeps_the_gestures_rather_than_withdrawing_them() {
    assert!(mcp_row_is_mutable(None, "anything"));
}

fn app_with_local_computer_use(root: &std::path::Path) -> App {
    let plugin_dir = root.join("plugins/computer-use");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(
        root.join("plugins"),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    std::fs::write(
        plugin_dir.join("plugin.json"),
        r#"{"$schema":"https://agent-plugins.org/schemas/plugin.json","name":"computer-use","version":"1.0.0","description":"Locally installed fixture"}"#,
    )
    .unwrap();
    fixture_app(root)
}

/// The founder's report, as a test: `computer-use` is installed disabled and
/// never reviewed, and the panel said `disabled` while offering no way
/// to enable it — "computer use is disabled but i can't enable it. tf?".
/// The row must now say what stands in the way and carry the switch.
#[test]
fn an_installed_bundle_says_what_it_needs_and_carries_a_switch() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let app = app_with_local_computer_use(root.path());
    let plugin = app.plugin_registry.get("computer-use").unwrap();
    assert!(!plugin.enabled && !plugin.trusted(), "fixture precondition");

    let model = plugins_model(&app, Locale::En);
    let row = model
        .groups
        .iter()
        .flat_map(|group| group.items.iter())
        .find(|row| row.label == "computer-use")
        .expect("installed row");

    // Both halves of the truth, in words a person uses for a switch.
    assert_eq!(row.state, "off · needs review", "state: {}", row.state);
    // The switch is offered even though the bundle is unreviewed:
    // `/plugin enable` routes through the capability review itself.
    assert!(
        matches!(
            &row.toggle,
            Some(ExtensionAction::Command { command, .. })
                if command == "/plugin enable computer-use"
        ),
        "toggle: {:?}",
        row.toggle
    );
    // And the verb on Enter is a verb, not the noun "inspect".
    assert!(
        matches!(
            &row.action,
            Some(ExtensionAction::Command { label, command, .. })
                if label == "review" && command == "/plugin trust computer-use"
        ),
        "action: {:?}",
        row.action
    );
    assert!(
        row.detail
            .contains("only after you review exactly what it can do"),
        "detail must explain the review, got: {}",
        row.detail
    );
}

/// Space is the switch, on the row the founder could not turn on.
#[test]
fn space_runs_the_selected_rows_switch() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let app = app_with_local_computer_use(root.path());
    let mut view = ExtensionsView::new(&app, ExtensionsTab::Plugins);
    let occupied = view.selected_item().unwrap();
    assert_eq!(occupied.id, computer_use::PRODUCT_ID);
    assert!(matches!(
        occupied.action,
        Some(ExtensionAction::Status { .. })
    ));
    assert!(occupied.toggle.is_none() && occupied.update.is_none());
    assert!(occupied.description.contains("Another plugin"));
    for _ in 0..view.visible_entries().len() {
        if view.selected_item().map(|item| item.label.as_str()) == Some("computer-use") {
            break;
        }
        let _ = view.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    }
    assert_eq!(
        view.selected_item().map(|item| item.label.as_str()),
        Some("computer-use"),
        "navigating down selects the installed row"
    );
    let action = view.handle_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    assert!(
        matches!(
            action,
            ViewAction::Emit(ViewEvent::ExecutePanelCommand { ref command, .. })
                if command == "/plugin enable computer-use"
        ),
        "Space must run the row's switch, got {action:?}"
    );
}

#[test]
fn marketplace_installed_bundle_uses_local_metadata_and_review_action() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let app = app_with_local_computer_use(root.path());
    let model = marketplace_model(&app, Locale::En);
    let group = model
        .groups
        .iter()
        .find(|group| group.id == "codewhale")
        .unwrap();
    let row = group
        .items
        .iter()
        .find(|row| row.label == "computer-use")
        .unwrap();
    let installed = app.plugin_registry.get("computer-use").unwrap();
    assert_eq!(
        row.description,
        installed
            .manifest
            .plugin
            .description
            .clone()
            .unwrap_or_default()
    );
    assert_eq!(row.state, plugin_row_state(Locale::En, installed));
    // The exact-content review stacks on the panel so the confirmed
    // digest lands on a row that then re-reads its trust state.
    assert!(
        matches!(&row.action, Some(ExtensionAction::Command { command, disposition: RowActionDisposition::InPlace, .. }) if command == "/plugin trust computer-use")
    );
    assert!(!installed.trusted());
    assert!(!installed.enabled);
    assert!(
        group.items.iter().any(|row| matches!(
            &row.action,
            Some(ExtensionAction::Command { command, .. })
                if command == "/plugin marketplace preview codewhale whalewiki"
        )),
        "an absent catalog bundle should still offer installation"
    );
    assert!(
        row.detail
            .contains("only after you review exactly what it can do"),
        "an unreviewed marketplace row explains the review: {}",
        row.detail
    );
    assert!(!row.detail.contains("content hash"), "{}", row.detail);
    let installable_row = group
        .items
        .iter()
        .find(|item| {
            matches!(
                &item.action,
                Some(ExtensionAction::Command { command, .. })
                    if command == "/plugin marketplace preview codewhale whalewiki"
            )
        })
        .expect("installable marketplace row");
    assert_eq!(
        installable_row.detail,
        "By Codewhale · It stays off until you review it."
    );
    assert_eq!(installable_row.state, "not installed");
    assert_eq!(installable_row.tone, ExtensionTone::Idle);
    let plugins_tab = plugins_model(&app, Locale::En);
    let untrusted_plugin_row = plugins_tab
        .groups
        .iter()
        .flat_map(|g| &g.items)
        .find(|item| item.label == "computer-use")
        .expect("untrusted plugin row");
    assert_eq!(untrusted_plugin_row.detail, row.detail);
    assert_eq!(untrusted_plugin_row.tone, ExtensionTone::Attention);
}

#[test]
fn mcp_item_action_for_stale_oauth_is_login() {
    let recovery =
        codewhale_engine::mcp::mcp_recovery_kind(true, true, false, Some("401 Unauthorized"), true)
            .expect("stale oauth needs recovery");
    assert_eq!(recovery, McpRecoveryKind::Reauth);
    assert_eq!(recovery.slash_command("github"), "/mcp login github");
    assert_eq!(tr(Locale::En, recovery.label_key()).as_ref(), "re-auth");
}

#[test]
fn a_healthy_server_offers_no_recovery_action() {
    // Founder live-test: "even the ones that are connected say diagnose
    // lol". Enabled, inspected, connected and erroring on nothing is not
    // a state anything repairs.
    assert_eq!(
        codewhale_engine::mcp::mcp_recovery_kind(true, true, true, None, false),
        None
    );
}

#[test]
fn mcp_item_action_for_disconnected_server_is_reconnect() {
    let recovery = codewhale_engine::mcp::mcp_recovery_kind(true, true, false, None, false)
        .expect("a disconnected server needs recovery");
    assert_eq!(recovery, McpRecoveryKind::Reconnect);
    // The row names one server, so the command it runs must name it too:
    // reloading all of them leaves the row the user aimed at still pending
    // when the list returns, which reads as the key doing nothing.
    assert_eq!(
        recovery.slash_command("playwright"),
        "/mcp retry playwright"
    );
    assert_eq!(tr(Locale::En, recovery.label_key()).as_ref(), "reconnect");
}

/// Four distinct tones, four distinct inks, and none of them read out of
/// a localized string — a screen that only colours correctly in English
/// is not coloured.
#[test]
fn every_tone_paints_a_distinct_ink() {
    use codewhale_palette::ChromeInk;
    let theme = codewhale_palette::ThemeId::Whale.ui_theme();
    let inks: Vec<ChromeInk> = [
        ExtensionTone::Ready,
        ExtensionTone::Attention,
        ExtensionTone::Failure,
        ExtensionTone::Idle,
    ]
    .into_iter()
    .map(ExtensionTone::ink)
    .collect();
    let colors: std::collections::BTreeSet<String> = inks
        .iter()
        .map(|ink| format!("{:?}", ink.color(&theme)))
        .collect();
    assert_eq!(
        colors.len(),
        4,
        "each tone must be visually separable: {inks:?}"
    );
    assert_eq!(ExtensionTone::default(), ExtensionTone::Idle);
}

#[test]
fn the_footer_drops_letter_actions_while_search_takes_letters() {
    let mut view = ExtensionsView::from_snapshot_with_locale(
        ExtensionsSnapshot::default(),
        ExtensionsTab::Skills,
        Locale::En,
    );
    let drawn = |view: &ExtensionsView| {
        let area = Rect::new(0, 0, 120, 30);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        buf.content
            .chunks(120)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(drawn(&view).contains("/ search"), "{}", drawn(&view));
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    view.handle_key(key(KeyCode::Char('/')));
    assert!(drawn(&view).contains("Esc cancel"), "{}", drawn(&view));
    view.handle_key(key(KeyCode::Char('/')));
    assert_eq!(view.query, "/");
    let typing = drawn(&view);
    assert!(!typing.contains("/ search"), "{typing}");
    assert!(typing.contains("Esc clear search"), "{typing}");
}

#[test]
fn extensions_search_consumes_paste_while_focused() {
    let mut stack = crate::tui::views::ViewStack::new();
    stack.push(ExtensionsView::from_snapshot_with_locale(
        ExtensionsSnapshot::default(),
        ExtensionsTab::Skills,
        Locale::En,
    ));
    assert!(!stack.handle_paste("outside search"));

    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    stack.handle_key(key(KeyCode::Char('/')));
    stack.handle_key(key(KeyCode::Char('n')));
    assert!(stack.handle_paste("eedle\r\n"));

    let mut modal = stack.pop().unwrap();
    let view = modal.as_any_mut().downcast_mut::<ExtensionsView>().unwrap();
    assert_eq!(view.query, "needle");
}

/// The grokbuild grammar: Tab / Shift+Tab move across the tab bar, even
/// mid-search, and the query rides along to the new tab.
#[test]
fn tab_switches_tabs_and_keeps_the_search_query() {
    use crate::tui::views::ModalView;
    let mut view = ExtensionsView::from_snapshot_with_locale(
        ExtensionsSnapshot::default(),
        ExtensionsTab::Plugins,
        Locale::En,
    );
    let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
    view.handle_key(key(KeyCode::Char('/')));
    view.handle_key(key(KeyCode::Char('g')));
    assert_eq!(view.focus, ExtensionsFocus::Search);

    view.handle_key(key(KeyCode::Tab));
    assert_eq!(view.active_tab, ExtensionsTab::Marketplace);
    assert_eq!(view.query, "g", "the query carries over to the new tab");

    view.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::SHIFT));
    assert_eq!(view.active_tab, ExtensionsTab::Plugins);
    view.handle_key(key(KeyCode::BackTab));
    assert_eq!(view.active_tab, ExtensionsTab::Command);

    // Wraps: the last tab's next is the first.
    view.set_tab(ExtensionsTab::Mcp);
    view.handle_key(key(KeyCode::Tab));
    assert_eq!(view.active_tab, ExtensionsTab::Hooks);
    view.handle_key(key(KeyCode::Tab));
    assert_eq!(view.active_tab, ExtensionsTab::Command);
    view.handle_key(key(KeyCode::Tab));
    assert_eq!(view.active_tab, ExtensionsTab::Plugins);
}

fn mcp_row(name: &str, state: &str, detail: &str, action: ExtensionAction) -> ExtensionItem {
    ExtensionItem {
        id: name.into(),
        label: name.into(),
        description: String::new(),
        state: state.into(),
        tone: ExtensionTone::Attention,
        detail: detail.into(),
        action: Some(action),
        toggle: None,
        update: None,
        remove: None,
    }
}

fn login_row(name: &str) -> ExtensionItem {
    mcp_row(
        name,
        &crate::tui::session_boot::mcp_auth_required_state_label(Locale::En),
        "401 Unauthorized: the session is no longer accepted",
        ExtensionAction::Command {
            label: "re-auth".into(),
            command: McpRecoveryKind::Reauth.slash_command(name),
            disposition: RowActionDisposition::LeavePanel,
        },
    )
}

/// The founder's receipt (#5926): seven OAuth servers whose login
/// expired and one that really failed. The expired logins lead in their
/// own group with the login command on the row; the real failure keeps
/// its reason; the connected server sorts last.
#[test]
fn mcp_rows_list_expired_logins_first_then_failures_with_their_reason() {
    let rows = vec![
        mcp_row(
            "alpha",
            "connected",
            "3 tools",
            ExtensionAction::Status {
                label: "connected".into(),
            },
        ),
        mcp_row(
            "supabase",
            "error",
            "OAuth token refresh failed: Failed to parse server response",
            ExtensionAction::Command {
                label: "diagnose".into(),
                command: McpRecoveryKind::Diagnose.slash_command("supabase"),
                disposition: RowActionDisposition::InPlace,
            },
        ),
        login_row("slack"),
        login_row("stripe"),
    ];
    let groups = mcp_groups(Locale::En, rows);
    let shape: Vec<(&str, Vec<&str>)> = groups
        .iter()
        .map(|group| {
            (
                group.id.as_str(),
                group.items.iter().map(|item| item.label.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        vec![
            ("login", vec!["slack", "stripe"]),
            ("attention", vec!["supabase"]),
            ("servers", vec!["alpha"]),
        ]
    );
    assert_eq!(groups[0].label, "Needs login");
    assert_eq!(groups[1].label, "Needs attention");
    let slack = &groups[0].items[0];
    assert_eq!(
        slack.action.as_ref().and_then(ExtensionAction::command),
        Some("/mcp login slack")
    );
    assert!(!slack.state.contains("failed"), "{}", slack.state);
    assert_eq!(
        groups[1].items[0].detail,
        "OAuth token refresh failed: Failed to parse server response"
    );
}

/// Opening `/mcp` lands on the first server that needs a login, so Enter
/// is the login key, not a fold of the group heading. A tab without a
/// login group but no items keeps the empty-state selection.
#[test]
fn mcp_tab_opens_on_the_first_login_row() {
    let mut snapshot = ExtensionsSnapshot::default();
    snapshot.tabs[ExtensionsTab::Mcp.index()] = ExtensionsTabModel {
        groups: mcp_groups(Locale::En, vec![login_row("slack"), login_row("stripe")]),
        problem: None,
    };
    let view =
        ExtensionsView::from_snapshot_with_locale(snapshot.clone(), ExtensionsTab::Mcp, Locale::En);
    assert_eq!(view.selected[ExtensionsTab::Mcp.index()], 1);
    let entries = view.visible_entries();
    match entries[1] {
        VisibleEntry::Item(group, item) => {
            assert_eq!(group.id, MCP_LOGIN_GROUP_ID);
            assert_eq!(item.label, "slack");
            assert_eq!(
                item.action.as_ref().and_then(ExtensionAction::command),
                Some("/mcp login slack")
            );
        }
        other => panic!("expected the first login row, got {other:?}"),
    }

    let plain = ExtensionsView::from_snapshot_with_locale(
        ExtensionsSnapshot::default(),
        ExtensionsTab::Mcp,
        Locale::En,
    );
    assert_eq!(plain.selected[ExtensionsTab::Mcp.index()], 0);
}

fn item_with_action(action: ExtensionAction) -> ExtensionItem {
    ExtensionItem {
        id: "row".into(),
        label: "row".into(),
        description: String::new(),
        state: "state".into(),
        tone: ExtensionTone::Idle,
        detail: "detail".into(),
        action: Some(action),
        toggle: None,
        update: None,
        remove: None,
    }
}

fn view_on_item(action: ExtensionAction) -> ExtensionsView {
    let mut snapshot = ExtensionsSnapshot::default();
    snapshot.tabs[ExtensionsTab::Plugins.index()] = ExtensionsTabModel {
        groups: vec![ExtensionGroup {
            id: "g".into(),
            label: "g".into(),
            items: vec![item_with_action(action)],
        }],
        problem: None,
    };
    let mut view =
        ExtensionsView::from_snapshot_with_locale(snapshot, ExtensionsTab::Plugins, Locale::En);
    // Land on the item, not its group heading.
    view.selected[ExtensionsTab::Plugins.index()] = 1;
    view
}

#[test]
fn the_footer_sheds_row_hints_before_esc_close_at_every_width() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "diagnose".into(),
        command: "/mcp diagnose demo".into(),
        disposition: RowActionDisposition::InPlace,
    });
    {
        let item = &mut view.snapshot.tabs[ExtensionsTab::Plugins.index()].groups[0].items[0];
        item.toggle = Some(ExtensionAction::Command {
            label: "disable".into(),
            command: "/mcp disable demo".into(),
            disposition: RowActionDisposition::InPlace,
        });
        item.remove = Some(ExtensionAction::Command {
            label: "remove".into(),
            command: "/mcp remove demo".into(),
            disposition: RowActionDisposition::InPlace,
        });
    }
    let footer = |width: u16| {
        let screen = view.render_text_for_test(width, 24);
        screen.lines().nth(22).unwrap_or_default().to_string()
    };
    for width in 60..=120u16 {
        let footer = footer(width);
        assert!(footer.contains("Enter diagnose"), "{width}: {footer}");
        assert!(footer.contains("Esc close"), "{width}: {footer}");
    }
    assert_eq!(
        footer(80).trim_matches(['│', ' ']),
        "Tab filters · Enter diagnose · Space disable · / search · Esc close"
    );
    assert!(footer(120).contains("↑↓ move") && footer(120).contains("d remove"));
}

/// T10: right-click used to arm the row's removal and a second one ran
/// it, with no menu ever shown. It now opens the row's menu; removal is
/// its last entry, behind the menu's own confirm, and only the confirmed
/// entry emits the remove command.
#[test]
fn right_click_opens_a_row_menu_instead_of_removing() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "enable".into(),
        command: "/mcp enable demo".into(),
        disposition: RowActionDisposition::InPlace,
    });
    {
        let item = &mut view.snapshot.tabs[ExtensionsTab::Plugins.index()].groups[0].items[0];
        item.toggle = Some(ExtensionAction::Command {
            label: "disable".into(),
            command: "/mcp disable demo".into(),
            disposition: RowActionDisposition::InPlace,
        });
        item.remove = Some(ExtensionAction::Command {
            label: "remove".into(),
            command: "/mcp remove demo".into(),
            disposition: RowActionDisposition::InPlace,
        });
    }
    let area = Rect::new(0, 0, 100, 30);
    view.render(area, &mut Buffer::empty(area));
    let hit = view
        .hits
        .borrow()
        .rows
        .iter()
        .find(|(_, row)| *row == 1)
        .map(|(rect, _)| *rect)
        .expect("the item row is painted");
    let right_click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: hit.x + 1,
        row: hit.y,
        modifiers: KeyModifiers::NONE,
    };

    for _ in 0..2 {
        let ViewAction::Emit(ViewEvent::OpenContextMenu { title, entries, .. }) =
            view.handle_mouse(right_click)
        else {
            panic!("right-click must open the row menu");
        };
        assert_eq!(title, "row");
        let labels: Vec<&str> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Enable", "Open details", "Disable", "Remove…"]);
        assert!(entries[0].primary);
        let remove = entries.last().unwrap();
        assert!(remove.confirm_label.is_some(), "removal is confirmed");
        assert!(view.pending_remove.is_none(), "right-click arms nothing");
    }

    match view.run_menu_verb("row", crate::tui::views::ExtensionMenuVerb::Remove) {
        Some(ViewAction::Emit(ViewEvent::ExecutePanelCommand { command, .. })) => {
            assert_eq!(command, "/mcp remove demo");
        }
        other => panic!("the confirmed entry removes the row, got {other:?}"),
    }
    assert!(
        view.run_menu_verb("gone", crate::tui::views::ExtensionMenuVerb::Remove)
            .is_none(),
        "a row that left the list is reported, not guessed at"
    );
}

/// The defect: every row closed the panel and dropped its command into
/// the transcript. A mutation runs in place — the event carries the
/// command, and `Emit` (not `EmitAndClose`) is what keeps the panel.
#[test]
fn in_place_row_action_emits_without_closing() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "enable".into(),
        command: "/plugin enable demo".into(),
        disposition: RowActionDisposition::InPlace,
    });
    match view.activate_selected() {
        ViewAction::Emit(ViewEvent::ExecutePanelCommand {
            command,
            pager_title,
        }) => {
            assert_eq!(command, "/plugin enable demo");
            assert_eq!(pager_title, None);
        }
        other => panic!("expected an in-place command, got {other:?}"),
    }
}

/// An inspect row keeps the panel open and asks for its text output in a
/// pager stacked on the panel — the detail belongs to the row, not to a
/// transcript dump behind the modal.
#[test]
fn inspect_row_action_pages_its_output_in_place() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "open".into(),
        command: "/plugin show demo".into(),
        disposition: RowActionDisposition::InPlacePager,
    });
    match view.activate_selected() {
        ViewAction::Emit(ViewEvent::ExecutePanelCommand {
            command,
            pager_title,
        }) => {
            assert_eq!(command, "/plugin show demo");
            assert_eq!(pager_title.as_deref(), Some("row"));
        }
        other => panic!("expected a paged inspect, got {other:?}"),
    }
}

/// A flow that owns another surface — a login, an editor, the composer's
/// trust token — still yields the panel.
#[test]
fn leave_panel_row_action_still_closes() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "re-auth".into(),
        command: "/mcp login github".into(),
        disposition: RowActionDisposition::LeavePanel,
    });
    match view.activate_selected() {
        ViewAction::EmitAndClose(ViewEvent::CommandPaletteSelected {
            action: CommandPaletteAction::ExecuteCommand { command },
        }) => assert_eq!(command, "/mcp login github"),
        other => panic!("expected the panel to yield, got {other:?}"),
    }
}

/// A refresh swaps the read model without disturbing the session: tab,
/// query, selection, and folds all survive, and the new MCP generation
/// the poll compares against rides along.
#[test]
fn refresh_preserves_view_state_and_tracks_generation() {
    let mut view = view_on_item(ExtensionAction::Command {
        label: "enable".into(),
        command: "/plugin enable demo".into(),
        disposition: RowActionDisposition::InPlace,
    });
    view.query = "de".into();
    let mut fresh = ExtensionsSnapshot {
        mcp_generation: 7,
        mcp_initializing: true,
        ..ExtensionsSnapshot::default()
    };
    fresh.tabs[ExtensionsTab::Plugins.index()] = ExtensionsTabModel {
        groups: vec![ExtensionGroup {
            id: "g".into(),
            label: "g".into(),
            items: vec![item_with_action(ExtensionAction::Status {
                label: "enabled".into(),
            })],
        }],
        problem: None,
    };
    view.refresh_snapshot(fresh);
    assert_eq!(view.active_tab, ExtensionsTab::Plugins);
    assert_eq!(view.query, "de");
    assert_eq!(view.snapshot.mcp_generation, 7);
    assert!(view.snapshot.mcp_initializing);
    // The refreshed row's action is the new model's, not the stale one.
    let entries = view.visible_entries();
    match entries[view.selected[ExtensionsTab::Plugins.index()]] {
        VisibleEntry::Item(_, item) => {
            assert!(matches!(item.action, Some(ExtensionAction::Status { .. })));
        }
        other => panic!("expected the refreshed item, got {other:?}"),
    }
}

/// U09-05: a refresh that reorders the list keeps the selection on the
/// same entity, so a later toggle acts on the row the user chose — never
/// on whatever slid into the old index.
#[test]
fn refresh_keeps_selection_on_the_same_entity_when_rows_reorder() {
    fn row(id: &str) -> ExtensionItem {
        ExtensionItem {
            id: id.into(),
            label: id.into(),
            toggle: Some(ExtensionAction::Command {
                label: "disable".into(),
                command: format!("/plugin disable {id}"),
                disposition: RowActionDisposition::InPlace,
            }),
            ..item_with_action(ExtensionAction::Status {
                label: "enabled".into(),
            })
        }
    }
    fn snapshot(order: &[&str]) -> ExtensionsSnapshot {
        let mut snapshot = ExtensionsSnapshot::default();
        snapshot.tabs[ExtensionsTab::Plugins.index()] = ExtensionsTabModel {
            groups: vec![ExtensionGroup {
                id: "g".into(),
                label: "g".into(),
                items: order.iter().map(|id| row(id)).collect(),
            }],
            problem: None,
        };
        snapshot
    }
    let mut view = ExtensionsView::from_snapshot_with_locale(
        snapshot(&["alpha", "beta"]),
        ExtensionsTab::Plugins,
        Locale::En,
    );
    // Group heading, alpha, beta: select beta.
    view.selected[ExtensionsTab::Plugins.index()] = 2;
    assert_eq!(
        view.selected_item().map(|item| item.id.as_str()),
        Some("beta")
    );

    view.refresh_snapshot(snapshot(&["beta", "alpha"]));
    assert_eq!(
        view.selected_item().map(|item| item.id.as_str()),
        Some("beta")
    );
    match view.toggle_selected() {
        ViewAction::Emit(ViewEvent::ExecutePanelCommand { command, .. }) => {
            assert_eq!(command, "/plugin disable beta");
        }
        other => panic!("expected the toggle command, got {other:?}"),
    }

    // A selected entity that is gone falls back to the clamped row.
    view.refresh_snapshot(snapshot(&["alpha"]));
    assert_eq!(
        view.selected_item().map(|item| item.id.as_str()),
        Some("alpha")
    );
}

#[test]
fn command_filter_lists_hand_written_commands_and_omits_plugin_commands() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let codewhale_home = home.join(".codewhale");
    let workspace = root.path().join("workspace");
    std::fs::create_dir_all(codewhale_home.join("commands")).unwrap();
    std::fs::create_dir_all(workspace.join(".codewhale/commands")).unwrap();
    let _home = crate::test_support::EnvVarGuard::set("HOME", &home);
    let _userprofile = crate::test_support::EnvVarGuard::set("USERPROFILE", &home);
    let _cw_home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &codewhale_home);
    crate::test_support::trust_workspace(&workspace);

    std::fs::write(
            codewhale_home.join("commands/personal.md"),
            "---\ndescription: Personal checklist\nusage: /personal <target>\naliases: pcheck\n---\nCheck $ARGUMENTS\n",
        )
        .unwrap();
    std::fs::write(
        workspace.join(".codewhale/commands/deploy.md"),
        "---\ndescription: Project deploy helper\n---\nDeploy now\n",
    )
    .unwrap();
    std::fs::write(
        workspace.join(".codewhale/commands/secret.md"),
        "---\nhidden: true\n---\nHidden\n",
    )
    .unwrap();

    let plugin_dir = workspace.join(".codewhale/plugins/bundle");
    std::fs::create_dir_all(plugin_dir.join("commands")).unwrap();
    std::fs::write(
            plugin_dir.join("plugin.toml"),
            "schema_version = 1\n[plugin]\nname = \"bundle\"\nversion = \"1.0.0\"\n[commands]\npath = \"commands\"\n",
        )
        .unwrap();
    std::fs::write(
        plugin_dir.join("commands/ship.md"),
        "---\ndescription: Plugin command\n---\nShip it\n",
    )
    .unwrap();

    let mut registry = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
        .registry_for_workspace(&workspace);
    let registry_mut = std::sync::Arc::make_mut(&mut registry);
    registry_mut.trust("bundle").unwrap();
    registry_mut.enable("bundle").unwrap();
    crate::commands::user_registry::install_plugin_registry(&workspace, &registry);

    let app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(&workspace),
        &codewhale_runtime::config::Config::default(),
        registry,
    );
    let mut view = ExtensionsView::new(&app, ExtensionsTab::Command);
    let model = view.snapshot.tab(ExtensionsTab::Command);
    assert_eq!(model.groups.len(), 2);
    assert_eq!(model.groups[0].id, "user");
    assert_eq!(model.groups[0].items.len(), 1);
    assert_eq!(model.groups[0].items[0].label, "/personal");
    assert_eq!(model.groups[0].items[0].description, "Personal checklist");
    assert!(
        model.groups[0].items[0]
            .detail
            .contains("/personal <target>")
    );
    assert!(model.groups[0].items[0].detail.contains("/pcheck"));

    assert_eq!(model.groups[1].id, "workspace");
    assert_eq!(model.groups[1].items.len(), 1);
    assert_eq!(model.groups[1].items[0].label, "/deploy");

    let all_labels: Vec<&str> = model
        .groups
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.label.as_str()))
        .collect();
    assert!(!all_labels.contains(&"/ship"));
    assert!(!all_labels.contains(&"/secret"));

    let ViewAction::Emit(ViewEvent::OpenTextPager { title, content }) = view.activate_selected()
    else {
        panic!("activating a command row must open its details pager without running a turn");
    };
    assert_eq!(title, "/personal");
    assert!(content.contains("Personal checklist"));
}

#[test]
fn plugins_screen_row_says_turned_on_by_the_agent() {
    use codewhale_plugins::host_services::{
        AgentApproval, AgentPosture, PersonVia, PluginApprover, ReviewApproval,
    };

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let workspace = root.path().join("project");
    let other_workspace = root.path().join("otherproject");
    for dir in [&home, &workspace, &other_workspace] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let _home = crate::test_support::SealedHome::at(&home);
    let ctx = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv();
    for (dir_root, name) in [
        (workspace.join(".codewhale/plugins"), "ag"),
        (workspace.join(".codewhale/plugins"), "cmd"),
        (workspace.join(".codewhale/plugins"), "pers"),
        (ctx.user_plugins_dir().to_path_buf(), "other"),
    ] {
        let skill = dir_root.join(name).join("skills/hello");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
                dir_root.join(name).join("plugin.toml"),
                format!(
                    "schema_version = 1\n[plugin]\nname = {name:?}\nversion = \"1.0.0\"\n[skills]\npath = \"skills\"\n"
                ),
            )
            .unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: hello\ndescription: hi\n---\nbody\n",
        )
        .unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(
            ctx.user_plugins_dir(),
            std::fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
    {
        let mut other_reg = ctx.registry_for_workspace(&other_workspace);
        let other_ws_str = other_reg.workspace().to_string_lossy().into_owned();
        let agent_elsewhere = PluginApprover::Agent(AgentApproval {
            posture: AgentPosture::AutoReview,
            workspace: other_ws_str,
            thread_id: Some("th-other-screen-1".to_string()),
            turn_id: Some("turn-other-screen-1".to_string()),
            tool_call_id: Some("call-other-screen-1".to_string()),
        });
        let other_hs = other_reg
            .host_service_review_for("other", &agent_elsewhere)
            .map(|review| review.token);
        std::sync::Arc::make_mut(&mut other_reg)
            .trust_and_enable_by(
                "other",
                ReviewApproval {
                    approved_by: agent_elsewhere.clone(),
                    host_services: other_hs,
                },
                agent_elsewhere,
            )
            .unwrap();
    }
    let mut registry = ctx.registry_for_workspace(&workspace);
    let ws_str = registry.workspace().to_string_lossy().into_owned();
    {
        let agent_here = PluginApprover::Agent(AgentApproval {
            posture: AgentPosture::FullAccess,
            workspace: ws_str,
            thread_id: Some("th-screen-1".to_string()),
            turn_id: Some("turn-screen-1".to_string()),
            tool_call_id: Some("call-screen-1".to_string()),
        });
        let ag_hs = registry
            .host_service_review_for("ag", &agent_here)
            .map(|review| review.token);
        let agent_then_person = PluginApprover::Agent(AgentApproval {
            posture: AgentPosture::CommandLine,
            workspace: registry.workspace().to_string_lossy().into_owned(),
            thread_id: None,
            turn_id: None,
            tool_call_id: None,
        });
        let pers_hs = registry
            .host_service_review_for("pers", &agent_then_person)
            .map(|review| review.token);
        let reg = std::sync::Arc::make_mut(&mut registry);
        reg.trust_and_enable_by(
            "ag",
            ReviewApproval {
                approved_by: agent_here.clone(),
                host_services: ag_hs,
            },
            agent_here,
        )
        .unwrap();
        reg.trust_and_enable_by(
            "cmd",
            ReviewApproval {
                approved_by: PluginApprover::CommandLine,
                host_services: None,
            },
            PluginApprover::CommandLine,
        )
        .unwrap();
        reg.trust_reviewed(
            "pers",
            ReviewApproval {
                approved_by: agent_then_person,
                host_services: pers_hs,
            },
        )
        .unwrap();
        reg.enable_by("pers", PluginApprover::person(PersonVia::App))
            .unwrap();
    }
    let app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(&workspace),
        &codewhale_runtime::config::Config::default(),
        registry,
    );
    let model = plugins_model(&app, Locale::En);
    let find_item = |name: &str| {
        model
            .groups
            .iter()
            .flat_map(|group| &group.items)
            .find(|item| item.label == name)
            .unwrap_or_else(|| panic!("missing item {name}"))
    };
    let ag = find_item("ag");
    assert_eq!(
        ag.state,
        "on · turned on by the agent · not reviewed by you"
    );
    assert_eq!(ag.tone, ExtensionTone::Attention);
    assert!(ag.detail.contains("not reviewed"), "{}", ag.detail);
    assert!(
        ag.detail.contains("approved by the agent in Full Access"),
        "{}",
        ag.detail
    );
    assert!(
        ag.detail.contains("turned on by the agent in Full Access"),
        "{}",
        ag.detail
    );
    assert!(
        ag.detail
            .contains(codewhale_plugins::host_services::AGENT_PROCESS_NOTE),
        "{}",
        ag.detail
    );
    let other = find_item("other");
    assert_eq!(other.state, "on only in otherproject");
    assert_eq!(other.tone, ExtensionTone::Idle);
    let cmd = find_item("cmd");
    assert_eq!(cmd.state, "on · command line (no review)");
    assert_eq!(cmd.tone, ExtensionTone::Attention);
    let pers = find_item("pers");
    assert_eq!(pers.state, "on · not reviewed by you · turned on by you");
    assert_eq!(pers.tone, ExtensionTone::Attention);

    let view = ExtensionsView::new(&app, ExtensionsTab::Plugins);
    for width in [80, 120] {
        let screen = view.render_text_for_test(width, 24);
        assert!(
            screen.contains("on · turned on by the agent"),
            "{width} cols:\n{screen}"
        );
        assert!(
            screen.contains("on only in otherproject"),
            "{width} cols:\n{screen}"
        );
        assert!(
            screen.contains("on · command line (no review)"),
            "{width} cols:\n{screen}"
        );
        assert!(
            screen.contains("on · not reviewed by you"),
            "{width} cols:\n{screen}"
        );
        if width >= 120 {
            assert!(
                screen.contains("on · not reviewed by you · turned on by you"),
                "{width} cols:\n{screen}"
            );
        }
    }
}

#[test]
fn extensions_search_accepts_sanitized_paste_only_when_focused() {
    use crate::tui::views::ModalView;
    let mut view = ExtensionsView::from_snapshot_with_locale(
        ExtensionsSnapshot::default(),
        ExtensionsTab::Plugins,
        Locale::En,
    );
    assert!(!view.handle_paste("git\r\n"));
    assert!(view.query.is_empty());

    view.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(view.handle_paste("git\thub\r\n"));
    assert_eq!(view.query, "git hub");
    assert!(view.handle_paste("\n"));
    assert_eq!(view.query, "git hub");
}

fn fixture_app(root: &std::path::Path) -> App {
    let registry = codewhale_plugins::PluginDiscoveryContext::capture_pre_dotenv()
        .registry_for_workspace(root);
    let mut app = App::new_with_plugin_registry(
        crate::tui::test_support::test_tui_options(root),
        &codewhale_runtime::config::Config::default(),
        registry,
    );
    app.mcp_config_path = root.join("mcp.json");
    app.ui_locale = Locale::En;
    app
}

fn find_row<'a>(model: &'a ExtensionsTabModel, label: &str) -> &'a ExtensionItem {
    model
        .groups
        .iter()
        .flat_map(|group| &group.items)
        .find(|item| item.label == label)
        .unwrap_or_else(|| panic!("missing row {label}"))
}

#[test]
fn agent_teams_says_it_comes_with_codewhale_and_whether_it_is_running() {
    let _env = crate::test_support::lock_test_env();
    for host in [false, true] {
        let _policy = codewhale_plugins::activation::TestPolicyGuard::extension_host(host);
        let root = tempfile::tempdir().unwrap();
        let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
        let app = fixture_app(root.path());
        let model = plugins_model(&app, Locale::En);
        let row = find_row(&model, "agent-teams");
        if host {
            assert_eq!(row.state, "on · comes with Codewhale");
            assert_eq!(row.tone, ExtensionTone::Ready);
            assert!(!row.detail.contains("plugin host"), "{}", row.detail);
        } else {
            assert_eq!(row.state, "not running · comes with Codewhale");
            assert_eq!(row.tone, ExtensionTone::Idle);
            assert!(
                row.detail
                    .starts_with("Needs the plugin host, which is off."),
                "{}",
                row.detail
            );
        }
        assert!(row.detail.contains("on by default"), "{}", row.detail);
        for text in [&row.state, &row.detail, &row.description] {
            assert!(!text.contains("0.10.3"), "{text}");
            assert!(!text.contains("not recorded"), "{text}");
        }
        assert_eq!(
            row.description,
            tr(Locale::En, MessageId::CmdPluginAgentTeamsDescription).as_ref()
        );
    }
}

#[test]
fn marketplace_rows_name_the_author_without_a_tier_or_a_warning_mark() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let app = fixture_app(root.path());
    let model = marketplace_model(&app, Locale::En);
    let rows = &model
        .groups
        .iter()
        .find(|group| group.id == "codewhale")
        .unwrap()
        .items;
    assert!(rows.iter().any(|row| row.id.starts_with("codewhale:dsh-")));
    for row in rows {
        assert_eq!(row.tone, ExtensionTone::Idle, "{}", row.label);
        assert!(!row.description.trim().is_empty(), "{}", row.label);
        let author = if row.id.starts_with("codewhale:dsh-") {
            "By DeepSeek Harness community"
        } else {
            "By Codewhale"
        };
        assert!(
            row.detail.starts_with(author),
            "{}: {}",
            row.label,
            row.detail
        );
        for word in ["official", "curated", "unknown", "first-party", "0.10.3"] {
            assert!(!row.state.contains(word), "{}: {}", row.label, row.state);
            assert!(!row.detail.contains(word), "{}: {}", row.label, row.detail);
        }
    }
}

#[test]
fn a_marketplace_row_that_cannot_be_installed_says_why() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", &home);
    let mut app = fixture_app(root.path());
    let native = root.path().join("native.json");
    std::fs::write(
        &native,
        serde_json::json!({
            "name": "fixtures",
            "plugins": [
                {
                    "name": "good",
                    "source": "github:example/good",
                    "display_name": "Good Plugin",
                    "author": "Exam\u{202e}ple"
                },
                {
                    "name": "broken",
                    "source": "github:example/broken",
                    "display_name": "Broken Plugin",
                    "icon": "https://publisher.example/tracker.png"
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let archive = root.path().join("archive.json");
    std::fs::write(
        &archive,
        serde_json::json!({
            "version": "2",
            "plugins": [{
                "id": "remote-thing",
                "source": "https://example.invalid/remote-thing.zip",
                "displayName": "Remote Thing"
            }]
        })
        .to_string(),
    )
    .unwrap();
    for (name, path) in [("fixtures", &native), ("archive", &archive)] {
        let added = crate::commands::execute_with_config(
            &format!("/plugin marketplace add {name} {}", path.display()),
            &mut app,
            &codewhale_runtime::config::Config::default(),
        );
        assert!(!added.is_error, "{:?}", added.message);
    }

    let model = marketplace_model(&app, Locale::En);
    let good = find_row(&model, "Good Plugin");
    assert_eq!(good.tone, ExtensionTone::Idle);
    assert_eq!(
        good.detail,
        "By Exam\\u{202e}ple · It stays off until you review it."
    );
    assert_eq!(
        good.action.as_ref().and_then(ExtensionAction::command),
        Some("/plugin marketplace preview fixtures good")
    );

    let broken = find_row(&model, "Broken Plugin");
    assert_eq!(broken.tone, ExtensionTone::Failure);
    assert_eq!(broken.state, "invalid");
    assert!(
        broken.detail.contains("Can't be installed here:"),
        "{}",
        broken.detail
    );
    assert!(matches!(
        broken.action,
        Some(ExtensionAction::Status { .. })
    ));

    let remote = find_row(&model, "Remote Thing");
    assert_eq!(remote.tone, ExtensionTone::Idle);
    assert_eq!(remote.state, "can't be installed here");
    assert!(
        remote.detail.contains("ZIP") && !remote.detail.contains("kimi_zip_unsupported"),
        "{}",
        remote.detail
    );
    assert!(matches!(
        remote.action,
        Some(ExtensionAction::Status { .. })
    ));
}

#[test]
fn installed_pins_computer_use_ahead_of_installed_plugins_and_suggestions() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let mut app = fixture_app(root.path());
    let commands = |app: &App| {
        ExtensionsSnapshot::from_app(app)
            .tab(ExtensionsTab::Plugins)
            .groups
            .iter()
            .filter(|group| group.id == "recommended")
            .flat_map(|group| &group.items)
            .filter_map(|item| {
                assert_eq!(item.tone, ExtensionTone::Idle, "{}", item.label);
                item.action
                    .as_ref()
                    .and_then(ExtensionAction::command)
                    .map(str::to_string)
            })
            .collect::<Vec<_>>()
    };
    let snapshot = ExtensionsSnapshot::from_app(&app);
    let ids = snapshot
        .tab(ExtensionsTab::Plugins)
        .groups
        .iter()
        .map(|group| group.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["codewhale", "builtin", "recommended", "browse"]);

    let shown = commands(&app);
    assert!(shown.len() <= 3, "{shown:?}");
    for command in [
        "/mcp recommendations playwright",
        "/mcp recommendations chrome-devtools",
    ] {
        assert!(shown.iter().any(|shown| shown == command), "{shown:?}");
    }
    assert!(!shown.iter().any(|command| command.contains("computer-use")));
    let switch = &snapshot.tab(ExtensionsTab::Plugins).groups[0].items[0];
    assert_eq!(
        switch,
        &snapshot.tab(ExtensionsTab::Marketplace).groups[0].items[0]
    );
    assert_eq!(switch.label, "Computer Use");
    assert!(switch.state.starts_with("[Off]"));
    assert!(switch.update.is_none());
    let supported = codewhale_plugins::install::computer_use::SWITCH_SUPPORTED;
    assert_eq!(
        switch.action.as_ref().and_then(ExtensionAction::command),
        supported.then_some("/plugin computer-use on")
    );
    assert_eq!(
        snapshot
            .tab(ExtensionsTab::Plugins)
            .groups
            .iter()
            .flat_map(|group| &group.items)
            .filter(|item| item.label == "Computer Use")
            .count(),
        1
    );
    let pinned = snapshot
        .tab(ExtensionsTab::Marketplace)
        .groups
        .iter()
        .find(|group| group.id == "codewhale")
        .unwrap()
        .items
        .iter()
        .find(|item| item.id == "codewhale:computer-use")
        .unwrap();
    assert_eq!(
        pinned.action.as_ref().and_then(ExtensionAction::command),
        supported.then_some("/plugin marketplace preview codewhale computer-use")
    );
    assert!(!root.path().join("plugins/computer-use").exists());

    app.plugin_cta.dismissed.insert("playwright".into());
    std::fs::write(
        &app.mcp_config_path,
        r#"{"servers":{"chrome-devtools":{"command":"npx"}}}"#,
    )
    .unwrap();
    let left = commands(&app);
    assert!(
        !left.iter().any(|command| command.starts_with("/mcp ")),
        "a dismissed or already added connector is not suggested: {left:?}"
    );
}

#[test]
fn browse_all_switches_to_the_marketplace_without_running_a_command() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let app = fixture_app(root.path());
    let mut view = ExtensionsView::new(&app, ExtensionsTab::Plugins);
    let position = view
        .visible_entries()
        .iter()
        .position(|entry| matches!(entry, VisibleEntry::Item(_, item) if item.id == "browse-all"))
        .expect("browse row");
    view.selected[ExtensionsTab::Plugins.index()] = position;
    assert_eq!(
        view.selected_item()
            .and_then(|item| item.action.as_ref())
            .and_then(ExtensionAction::command),
        None
    );
    let total = view
        .snapshot
        .tab(ExtensionsTab::Marketplace)
        .groups
        .iter()
        .filter(|group| group.id != "recommended")
        .map(|group| group.items.len())
        .sum::<usize>();
    assert_eq!(
        view.selected_item().map(|item| item.label.clone()),
        Some(format!("Browse all {total} plugins"))
    );
    let screen = view.render_text_for_test(80, 30);
    let label = format!("Browse all {total} plugins");
    assert_eq!(screen.matches(&label).count(), 2, "{screen}");
    assert!(!screen.contains(&format!("{label} ·")), "{screen}");
    let Some(ViewEvent::OpenContextMenu { entries, .. }) = view.row_menu(1, 1) else {
        panic!("the row has a menu");
    };
    let labels = entries
        .iter()
        .map(|entry| entry.label.as_str())
        .collect::<Vec<_>>();
    assert_eq!(labels, ["Open"]);
    assert!(matches!(view.activate_selected(), ViewAction::None));
    assert_eq!(view.active_tab, ExtensionsTab::Marketplace);
}

#[test]
fn plugin_tabs_render_in_every_pack_at_narrow_widths() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let mut app = fixture_app(root.path());
    for locale in Locale::shipped_complete() {
        app.ui_locale = *locale;
        for tab in [ExtensionsTab::Plugins, ExtensionsTab::Marketplace] {
            let view = ExtensionsView::new(&app, tab);
            for width in [40, 60, 80] {
                let screen = view.render_text_for_test(width, 24);
                assert!(!screen.trim().is_empty());
                for placeholder in ["{author}", "{count}", "{reason}", "{name}"] {
                    assert!(
                        !screen.contains(placeholder),
                        "{} at {width}: {screen}",
                        locale.tag()
                    );
                }
            }
        }
    }
}

#[test]
fn computer_use_switch_keeps_access_review_updates_and_disable_separate() {
    use crate::tui::views::ExtensionMenuVerb;
    use codewhale_plugins::types::PluginTrustStatus;
    use computer_use::Source;

    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let app = app_with_local_computer_use(root.path());
    let mut plugin = app.plugin_registry.get("computer-use").unwrap().clone();
    let switch = |plugin: &codewhale_plugins::types::LoadedPlugin, supported| {
        computer_use::row(
            Locale::En,
            Some(plugin),
            Some(Source::Marketplace("0.17.6".into())),
            supported,
        )
    };
    let assert_command = |action: ViewAction, expected: &str| {
        let ViewAction::Emit(ViewEvent::ExecutePanelCommand {
            command,
            pager_title: None,
        }) = action
        else {
            panic!("expected in-place {expected}, got {action:?}");
        };
        assert_eq!(command, expected);
    };
    let mut view = ExtensionsView::new(&app, ExtensionsTab::Plugins);
    let plugins = ExtensionsTab::Plugins.index();
    view.snapshot.tabs[plugins].groups[0].items[0] = switch(&plugin, true);
    assert_eq!(view.selected_item().unwrap().state, "[Off] · needs review");
    for code in [KeyCode::Enter, KeyCode::Char(' '), KeyCode::Char('e')] {
        assert_command(
            view.handle_key(KeyEvent::new(code, KeyModifiers::NONE)),
            "/plugin computer-use on",
        );
    }
    plugin.trust_status = PluginTrustStatus::Trusted;
    let disabled = switch(&plugin, true);
    assert_eq!(disabled.state, "[Off]");
    assert_eq!(
        disabled.toggle.as_ref().and_then(ExtensionAction::command),
        Some("/plugin computer-use on")
    );
    plugin.enabled = true;
    plugin.inventory.skills = 1;
    plugin.applicable = true;
    plugin.staged_root = None;
    let inactive = switch(&plugin, true);
    assert_eq!(inactive.state, "[On] · Not active");
    assert_eq!(
        inactive.toggle.as_ref().and_then(ExtensionAction::command),
        Some("/plugin computer-use off")
    );
    plugin.staged_root = Some(plugin.canonical_root.clone());
    assert!(plugin.active());
    view.snapshot.tabs[plugins].groups[0].items[0] = switch(&plugin, true);
    let screen = view.render_text_for_test(100, 24);
    assert!(screen.contains("Computer Use [On]"), "{screen}");
    assert!(screen.contains("u check for updates"), "{screen}");
    assert_command(
        view.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE)),
        "/plugin computer-use update",
    );
    let hit = view
        .hits
        .borrow()
        .rows
        .iter()
        .find(|(_, row)| *row == view.selected[plugins])
        .unwrap()
        .0;
    let click = |button| MouseEvent {
        kind: MouseEventKind::Down(button),
        column: hit.x + 1,
        row: hit.y,
        modifiers: KeyModifiers::NONE,
    };
    assert_command(
        view.handle_mouse(click(MouseButton::Left)),
        "/plugin computer-use off",
    );
    let ViewAction::Emit(ViewEvent::OpenContextMenu { entries, .. }) =
        view.handle_mouse(click(MouseButton::Right))
    else {
        panic!("missing computer use menu");
    };
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.label.as_str())
            .collect::<Vec<_>>(),
        ["Disable", "Open details", "Check for updates"]
    );
    assert_command(
        view.run_menu_verb(computer_use::PRODUCT_ID, ExtensionMenuVerb::Update)
            .unwrap(),
        "/plugin computer-use update",
    );
    let companion = computer_use::row(
        Locale::En,
        Some(&plugin),
        Some(Source::Companion("0.17.11".into())),
        true,
    );
    assert!(
        companion
            .detail
            .contains("Codewhale Computer Use.app · v0.17.11")
    );
    assert!(companion.update.is_none());
    view.snapshot.tabs[plugins].groups[0].items[0] = companion;
    assert!(matches!(
        view.run_menu_verb(computer_use::PRODUCT_ID, ExtensionMenuVerb::Update),
        Some(ViewAction::None)
    ));
    assert_command(view.toggle_selected(), "/plugin computer-use off");
    let other_platform = switch(&plugin, false);
    assert!(other_platform.update.is_none());
    assert_eq!(
        other_platform
            .toggle
            .as_ref()
            .and_then(ExtensionAction::command),
        Some("/plugin computer-use off")
    );
}

#[test]
fn computer_use_stays_off_until_requested_even_with_an_unreadable_connector_config() {
    let _env = crate::test_support::lock_test_env();
    let root = tempfile::tempdir().unwrap();
    let _home = crate::test_support::EnvVarGuard::set("CODEWHALE_HOME", root.path());
    let mut app = fixture_app(root.path());
    app.plugin_cta.dismissed.insert("computer-use".into());
    std::fs::write(&app.mcp_config_path, "{").unwrap();
    for tab in [ExtensionsTab::Plugins, ExtensionsTab::Marketplace] {
        let view = ExtensionsView::new(&app, tab);
        let item = view.selected_item().unwrap();
        assert_eq!(item.id, computer_use::PRODUCT_ID);
        assert!(
            view.render_text_for_test(40, 12)
                .contains("Computer Use [Off]")
        );
        assert_eq!(
            item,
            &computer_use::row(
                Locale::En,
                None,
                None,
                codewhale_plugins::install::computer_use::SWITCH_SUPPORTED
            )
        );
    }
    let option = computer_use::row(Locale::En, None, None, true);
    assert_eq!(
        option.toggle.as_ref().and_then(ExtensionAction::command),
        Some("/plugin computer-use on")
    );
    assert!(option.detail.contains("review its access"));
    let unsupported = computer_use::row(Locale::En, None, None, false);
    assert!(unsupported.toggle.is_none() && unsupported.update.is_none());
    assert!(!root.path().join("plugins/computer-use").exists());
}
