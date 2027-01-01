use super::*;

#[test]
fn multitoken_search_matches_across_title_workspace_branch_and_model() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo_a = tmp.path().join("alpha-api");
    let repo_b = tmp.path().join("beta-web");
    std::fs::create_dir_all(repo_a.join(".git/objects")).expect("git objects a");
    std::fs::create_dir_all(repo_a.join(".git/refs")).expect("git refs a");
    std::fs::create_dir_all(repo_b.join(".git/objects")).expect("git objects b");
    std::fs::create_dir_all(repo_b.join(".git/refs")).expect("git refs b");
    std::fs::write(
        repo_a.join(".git/HEAD"),
        "ref: refs/heads/feat/oauth-refresh\n",
    )
    .expect("head a");
    std::fs::write(repo_b.join(".git/HEAD"), "ref: refs/heads/main\n").expect("head b");

    let mut first = test_session_in(1, "Fix token refresh", repo_a.to_str().unwrap());
    first.model = "deepseek-v4-pro".to_string();
    let first_id = first.id.clone();

    let mut second = test_session_in(2, "Fix CSS layout", repo_b.to_str().unwrap());
    second.model = "qwen-coder-plus".to_string();
    let second_id = second.id.clone();

    let mut view = picker_with(vec![first, second], None);

    view.set_search_for_test("fix alpha-api oauth-refresh deepseek");
    assert_eq!(view.visible_session_ids(), vec![first_id.clone()]);

    view.set_search_for_test("fix beta-web main qwen");
    assert_eq!(view.visible_session_ids(), vec![second_id]);

    view.set_search_for_test("fix alpha-api qwen");
    assert!(view.visible_session_ids().is_empty());

    view.set_search_for_test("oauth-refresh");
    assert_eq!(view.visible_session_ids(), vec![first_id]);
}

#[test]
fn recovery_badge_and_ctrl_r_toggle_respect_search_and_rename_modes() {
    let first = test_session(1, "Interrupted work");
    let second = test_session(2, "Normal work");
    let first_id = first.id.clone();
    let second_id = second.id.clone();
    let mut view = picker_with(vec![first, second], None);
    view.recovery_sessions.insert(first_id.clone());
    view.apply_sort_and_filter();

    let non_recovery_idx = view
        .filtered
        .iter()
        .position(|s| s.id == second_id)
        .expect("normal session present");
    let lines = build_list_lines(
        &view.filtered,
        non_recovery_idx,
        120,
        0,
        5,
        false,
        "",
        "recent",
        false,
        false,
        "",
        None,
        None,
        None,
        &view.recovery_sessions,
        &HashMap::new(),
        Locale::En,
    );
    let recovery_row = lines
        .iter()
        .find(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
                .contains("Interrupted work")
        })
        .expect("recovery row should render");
    let row_text: String = recovery_row
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(row_text.contains("◆ Recovery"), "{row_text}");
    assert!(
        recovery_row
            .spans
            .iter()
            .any(|span| span.content.contains("◆ Recovery")
                && span.style.fg == Some(palette::STATUS_WARNING)),
        "recovery badge must use STATUS_WARNING"
    );

    let ctrl_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    view.handle_key(ctrl_r);
    assert!(view.recovery_only);
    assert_eq!(view.visible_session_ids(), vec![first_id.clone()]);

    view.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
    assert!(view.search_mode);
    view.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert_eq!(view.search_input, "r");
    assert!(view.recovery_only);
    view.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    view.search_input.clear();
    view.apply_sort_and_filter();

    view.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert!(view.rename_mode);
    view.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    assert_eq!(view.rename_input, "r");
    assert!(view.recovery_only);
    view.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));

    view.handle_key(ctrl_r);
    assert!(!view.recovery_only);
    assert_eq!(view.visible_session_ids().len(), 2);
    assert!(view.visible_session_ids().contains(&second_id));
}
