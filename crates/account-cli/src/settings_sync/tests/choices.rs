use super::*;

fn ship_default_model(computer: &Computer, name: &str) {
    let mut view = computer.view.lock().unwrap();
    view.settings.default_model = Some(model("deepseek", name));
    assert!(view.unchosen.contains(&SyncedField::DefaultModel));
}

fn cannot_tell(computer: &Computer, field: SyncedField, settings: SyncedSettings) {
    computer.choose(field, settings);
    computer.view.lock().unwrap().unproven.push(field);
}

fn turn_off_meanwhile(server: &Server, computer: &Computer, method: HttpMethod) {
    let path = computer.state_path().unwrap();
    server.during(method, move || {
        SyncState::under_lock(&path, || {
            let mut state = SyncState::load(&path)?;
            state.turn_off();
            state.save(&path)
        })
        .unwrap();
    });
}

fn quiet() -> Option<BackgroundSync> {
    Some(BackgroundSync::Done(SyncNews::default()))
}

#[test]
fn a_new_shipped_model_after_an_offer_never_reaches_the_account() {
    let me = SignIn::as_account("a");
    let server =
        Server::holding(json!({ "defaultModel": { "provider": "zai", "model": "GLM-5.2" } }));
    let before = server.stored();
    let computer = Computer::fresh().turned_on("a");
    me.check(&server, &computer);
    assert!(
        computer
            .state()
            .settled
            .contains(&SyncedField::DefaultModel)
    );

    ship_default_model(&computer, "deepseek-flash");
    assert_eq!(me.check(&server, &computer), quiet());
    assert_eq!(server.stored(), before);
    assert_eq!(server.saves(), 0);
    assert!(computer.untouched());
}

#[test]
fn a_new_shipped_model_after_a_match_never_reaches_the_account() {
    let me = SignIn::as_account("a");
    let server = Server::holding(
        json!({ "defaultModel": { "provider": "deepseek", "model": "deepseek-v4-pro" } }),
    );
    let before = server.stored();
    let computer = Computer::fresh().turned_on("a");
    assert_eq!(me.check(&server, &computer), quiet());
    assert!(
        computer
            .state()
            .settled
            .contains(&SyncedField::DefaultModel)
    );

    ship_default_model(&computer, "deepseek-flash");
    assert_eq!(me.check(&server, &computer), quiet());
    me.run(&server, &computer, &["push", "--yes"], None)
        .0
        .unwrap();
    assert_eq!(server.stored(), before);
    assert_eq!(server.saves(), 0);
}

#[test]
fn a_push_after_a_declined_offer_sends_the_default_only_when_told_to() {
    let me = SignIn::as_account("a");
    let server =
        Server::holding(json!({ "defaultModel": { "provider": "zai", "model": "GLM-5.2" } }));
    let computer = Computer::fresh();
    me.run(&server, &computer, &["pull"], Some("n\n"))
        .0
        .unwrap();
    assert!(
        computer
            .state()
            .settled
            .contains(&SyncedField::DefaultModel)
    );

    let (result, output) = me.run(&server, &computer, &["push", "--yes"], None);
    result.unwrap();
    assert!(output.contains("Left out: default model"), "{output}");
    me.run(&server, &computer, &["push"], Some("n\n"))
        .0
        .unwrap();
    assert_eq!(server.saves(), 0);

    me.run(&server, &computer, &["push"], Some("y\n"))
        .0
        .unwrap();
    assert_eq!(
        server.stored()["defaultModel"],
        json!({ "provider": "deepseek", "model": "deepseek-v4-pro" })
    );
    assert_eq!(
        computer.state().picked_model,
        Some(model("deepseek", "deepseek-v4-pro"))
    );
}

#[test]
fn a_value_that_may_be_an_old_default_is_not_sent_and_raises_no_question() {
    let me = SignIn::as_account("a");
    let server = Server::empty();
    let computer = Computer::fresh();
    cannot_tell(
        &computer,
        SyncedField::Theme,
        SyncedSettings {
            theme: Some("dark".into()),
            ..Default::default()
        },
    );
    cannot_tell(
        &computer,
        SyncedField::DefaultModel,
        SyncedSettings {
            default_model: Some(model("deepseek", "deepseek-v3.2")),
            ..Default::default()
        },
    );
    assert_eq!(me.check(&server, &computer), None);
    assert!(!computer.state_path().unwrap().exists());

    let computer = computer.turned_on("a");
    assert_eq!(me.check(&server, &computer), quiet());
    let (result, output) = me.run(&server, &computer, &["sync", "on", "--yes"], None);
    result.unwrap();
    assert!(output.contains("Left out: theme is dark here"), "{output}");
    assert_eq!(server.saves(), 0);

    server.store(json!({ "theme": "claude" }), 3);
    assert_eq!(
        me.check(&server, &computer),
        Some(BackgroundSync::Done(SyncNews {
            waiting: true,
            offered: None,
            disagree: false,
        }))
    );
    assert_eq!(server.stored()["theme"], "claude");
    assert_eq!(server.saves(), 0);
    assert!(computer.untouched());
}

#[test]
fn a_model_that_may_be_an_old_default_gives_way_to_the_account() {
    let me = SignIn::as_account("a");
    let old_default = || {
        let computer = Computer::fresh();
        cannot_tell(
            &computer,
            SyncedField::DefaultModel,
            SyncedSettings {
                default_model: Some(model("deepseek", "deepseek-v3.2")),
                ..Default::default()
            },
        );
        computer.turned_on("a")
    };
    for (provider, name, waiting, offered) in [
        ("deepseek", "deepseek-flash", true, None),
        ("zai", "GLM-5.2", false, Some(model("zai", "GLM-5.2"))),
    ] {
        let server =
            Server::holding(json!({ "defaultModel": { "provider": provider, "model": name } }));
        let computer = old_default();
        assert_eq!(
            me.check(&server, &computer),
            Some(BackgroundSync::Done(SyncNews {
                waiting,
                offered,
                disagree: false,
            }))
        );
        assert_eq!(server.saves(), 0);
        assert!(computer.untouched());
    }
}

#[test]
fn a_model_the_person_picked_is_sent_even_when_it_is_the_default() {
    let me = SignIn::as_account("a");
    let server = Server::empty();
    let computer = Computer::fresh().turned_on("a");
    me.check(&server, &computer);
    assert_eq!(server.saves(), 0);

    remember_picked_model(&computer, model("deepseek", "deepseek-v4-pro")).unwrap();
    me.check(&server, &computer);
    assert_eq!(
        server.stored()["defaultModel"],
        json!({ "provider": "deepseek", "model": "deepseek-v4-pro" })
    );

    ship_default_model(&computer, "deepseek-flash");
    me.check(&server, &computer);
    assert_eq!(server.stored()["defaultModel"]["model"], "deepseek-v4-pro");
    assert_eq!(server.saves(), 1);
}

#[test]
fn a_model_picked_while_a_change_waits_is_kept() {
    let me = SignIn::as_account("a");
    let server = Server::holding(
        json!({ "defaultModel": { "provider": "deepseek", "model": "deepseek-flash" } }),
    );
    let computer = Computer::fresh().turned_on("a");
    me.check(&server, &computer);
    assert!(computer.state().waiting.is_some());

    remember_picked_model(&computer, model("deepseek", "deepseek-v4-pro")).unwrap();
    assert!(!apply_waiting_with(&me.store, &computer).unwrap());
    assert!(computer.untouched());
}

#[test]
fn turning_sync_off_stops_a_background_check_in_progress() {
    let me = SignIn::as_account("a");
    for (method, saves) in [(HttpMethod::Get, 0), (HttpMethod::Put, 1)] {
        let server = Server::holding(json!({ "language": "fr" }));
        let computer = Computer::fresh().turned_on("a");
        computer.choose_theme("claude");
        turn_off_meanwhile(&server, &computer, method);
        assert_eq!(me.check(&server, &computer), None);
        assert_eq!(server.saves(), saves);
        let state = computer.state();
        assert_eq!(state.consent, Consent::Off);
        assert_eq!(state.waiting, None);
        assert!(!apply_waiting_with(&me.store, &computer).unwrap());
        assert!(computer.untouched());
    }
}

#[test]
fn turning_sync_off_stops_a_command_in_progress() {
    let me = SignIn::as_account("a");
    for already_off in [false, true] {
        for (method, saves) in [(HttpMethod::Get, 0), (HttpMethod::Put, 1)] {
            let server = Server::holding(json!({ "language": "fr" }));
            let computer = Computer::fresh();
            computer.choose_theme("claude");
            if already_off {
                answer_question(&computer, &account_hash("a"), false).unwrap();
            }
            turn_off_meanwhile(&server, &computer, method);
            assert!(
                me.run(&server, &computer, &["sync", "on", "--yes"], None)
                    .0
                    .is_err()
            );
            assert_eq!(server.saves(), saves);
            assert_eq!(computer.state().consent, Consent::Off);
            assert!(computer.untouched());
        }
    }
}

#[test]
fn a_save_without_a_clear_answer_is_never_called_unchanged() {
    let me = SignIn::as_account("a");
    let good = json!({ "schemaVersion": 1, "theme": "dark" });
    for (status, answer) in [
        (200, json!({ "settings": good })),
        (200, json!({ "settings": null, "revision": null })),
        (204, json!({})),
        (302, json!({})),
        (500, json!({})),
        (503, json!({})),
    ] {
        let server = Server::empty();
        *server.save_answer.lock().unwrap() = Some((status, answer));
        let computer = Computer::fresh();
        computer.choose_theme("dark");
        let error = me
            .run(&server, &computer, &["push", "--yes"], None)
            .0
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<SyncRefusal>(),
            Some(&SyncRefusal::Unconfirmed),
            "{status}"
        );
        let said = error.to_string();
        assert!(said.contains("codewhale account push --dry-run"), "{said}");
        assert!(!said.contains("Nothing was changed"), "{said}");
        assert!(computer.untouched());
        assert!(!computer.state_path().unwrap().exists());
    }
}

#[test]
fn a_damaged_record_forgets_the_account_and_says_so() {
    let me = SignIn::as_account("b");
    let server = Server::empty();
    let computer = Computer::fresh().turned_on("a");
    computer.choose_theme("dark");
    for damaged in ["not json", "{\"version\":9,\"consent\":\"on\"}"] {
        std::fs::write(computer.state_path().unwrap(), damaged).unwrap();
        me.run(&server, &computer, &["sync", "off"], None)
            .0
            .unwrap();
        assert_eq!(computer.state().consent, Consent::Off);
        assert!(!answer_question(&computer, &account_hash("b"), true).unwrap());

        let (result, _) = me.run(&server, &computer, &["push", "--yes"], None);
        let said = result.unwrap_err().to_string();
        assert!(said.contains("no longer knows which account"), "{said}");
        assert_eq!(server.saves(), 0);
    }

    me.run(&server, &computer, &["push"], Some("y\ny\n"))
        .0
        .unwrap();
    assert_eq!(server.stored()["theme"], "dark");
    let state = computer.state();
    assert_eq!(state.account, Some(account_hash("b")));
    assert_eq!(state.consent, Consent::Off);
    me.run(&server, &computer, &["push", "--yes"], None)
        .0
        .unwrap();
}

#[test]
fn changing_accounts_keeps_sync_off() {
    let server = Server::holding(json!({ "theme": "claude" }));
    let computer = Computer::fresh().turned_on("a");
    let other = SignIn::as_account("b");
    other
        .run(&server, &computer, &["sync", "off"], None)
        .0
        .unwrap();
    other
        .run(&server, &computer, &["pull"], Some("y\ny\n"))
        .0
        .unwrap();
    assert_eq!(computer.state().account, Some(account_hash("b")));
    assert_eq!(computer.state().consent, Consent::Off);
}

#[test]
fn an_answer_reports_whether_sync_is_really_on() {
    let (a, b) = (account_hash("a"), account_hash("b"));
    let computer = Computer::fresh();
    assert!(!answer_question(&computer, &a, false).unwrap());
    assert!(
        !answer_question(&computer, &a, true).unwrap(),
        "a no in another window wins"
    );

    let computer = Computer::fresh();
    assert!(answer_question(&computer, &a, true).unwrap());
    assert!(answer_question(&computer, &a, true).unwrap());
    assert!(!answer_question(&computer, &b, true).unwrap());
    assert_eq!(computer.state().account, Some(a.clone()));
    assert!(!answer_question(&computer, &a, false).unwrap());
    assert_eq!(computer.state().consent, Consent::Off);
}
