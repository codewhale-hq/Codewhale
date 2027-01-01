use super::*;

fn runtime_tool_item(
    id: &str,
    status: TurnItemLifecycleStatus,
    detail: Option<&str>,
    metadata: Value,
) -> TurnItemRecord {
    TurnItemRecord {
        schema_version: 2,
        id: id.to_string(),
        turn_id: "turn_1".to_string(),
        kind: TurnItemKind::ToolCall,
        status,
        summary: String::new(),
        detail: detail.map(ToString::to_string),
        metadata: Some(metadata),
        artifact_refs: Vec::new(),
        artifacts: Vec::new(),
        started_at: None,
        ended_at: None,
    }
}

fn persisted_source(
    source: &codewhale_engine::cost_status::NativeUsageSource,
    route: &codewhale_engine::cost_status::EffectiveRouteEnvelope,
    input: u32,
    output: u32,
) -> UsageSourceContribution {
    let usage = serde_json::from_value(json!({
        "input_tokens": input,
        "output_tokens": output
    }))
    .expect("usage");
    UsageSourceContribution::for_record(&source.reported(route, &usage))
}

fn source_key(contribution: &UsageSourceContribution) -> String {
    format!(
        "{}:{}",
        usage_source_fingerprint(&contribution.record.source_id),
        contribution
            .record
            .settlement
            .as_ref()
            .expect("settlement")
            .lineage()
    )
}

fn session_with_sources(
    id: &str,
    workspace: &Path,
    sources: Vec<UsageSourceContribution>,
) -> SessionMetadata {
    let mut metadata: SessionMetadata = serde_json::from_value(json!({
        "id": id,
        "title": id,
        "created_at": "2026-11-29T10:00:00Z",
        "updated_at": "2026-11-29T10:05:00Z",
        "message_count": 2,
        "total_tokens": 140,
        "model": "deepseek-chat",
        "workspace": workspace
    }))
    .expect("metadata");
    for source in sources {
        metadata
            .cost
            .accounted_usage_sources
            .insert(source.record.source_id.clone(), source);
    }
    metadata
}

fn write_fleet_ledger(workspace: &Path, tasks: &[(&str, &str, Option<&str>)]) {
    let fleet_dir = workspace.join(".codewhale");
    std::fs::create_dir_all(&fleet_dir).expect("fleet dir");
    std::fs::write(fleet_dir.join("fleet.lock"), b"").expect("fleet lock");
    let specs = tasks
        .iter()
        .map(|(id, role, _)| {
            json!({
                "id": id,
                "name": id,
                "instructions": id,
                "worker": { "role": role }
            })
        })
        .collect::<Vec<_>>();
    let mut lines = vec![
        json!({
            "record": "run_created",
            "run": {
                "id": "run-1",
                "name": "smoke",
                "status": "running",
                "task_specs": specs,
                "created_at": "2026-11-29T10:00:00Z"
            }
        })
        .to_string(),
    ];
    for (id, _, session) in tasks {
        lines.push(
            json!({
                "record": "task_enqueued",
                "entry": {
                    "run_id": "run-1",
                    "task_id": id,
                    "priority": 0,
                    "enqueued_at": "2026-11-29T10:00:01Z"
                }
            })
            .to_string(),
        );
        let mut receipt = json!({
            "run_id": "run-1",
            "task_id": id,
            "worker_id": "worker-1",
            "completed_at": "2026-11-29T10:04:00Z",
            "result": "pass"
        });
        if let Some(session) = session {
            receipt["saved_session_id"] = json!(session);
        }
        lines.push(json!({"record": "receipt_recorded", "receipt": receipt}).to_string());
    }
    std::fs::write(fleet_dir.join("fleet.jsonl"), lines.join("\n") + "\n")
        .expect("write fleet ledger");
}

#[test]
fn fleet_role_usage_surfaces_unlinked_and_shared_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    write_fleet_ledger(
        &workspace,
        &[
            ("task-1", "writer", Some("sess-writer")),
            ("task-2", "reviewer", None),
            ("task-3", "writer", Some("sess-writer")),
            ("task-4", "reviewer", Some("sess-missing")),
        ],
    );
    let route = codewhale_engine::cost_status::EffectiveRouteEnvelope::capture_observed(
        codewhale_config::ProviderKind::Deepseek,
        "deepseek",
        "deepseek-chat",
        Some("https://api.deepseek.com/v1"),
        "2026-11-29T10:00:00Z".parse::<DateTime<Utc>>().unwrap(),
    );
    let source = codewhale_engine::cost_status::NativeUsageSource::capture(
        "src-writer",
        codewhale_engine::cost_status::UsageSpendOwner::Primary,
    );
    let writer_source = persisted_source(&source, &route, 120, 30);
    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector
        .session(
            temp.path(),
            session_with_sources("sess-writer", &workspace, vec![writer_source.clone()]),
        )
        .expect("writer session");
    collector.fleet(&workspace).expect("fleet replay");
    let report = collector.finish().expect("finish report");

    let writer = &report.roles["writer"];
    assert_eq!(writer.recorded_tasks, 2);
    assert_eq!(writer.usage_report_samples, Some(1));
    assert_eq!(writer.input_tokens_known, Some(120));
    assert_eq!(writer.output_tokens_known, Some(30));
    assert_eq!(writer.known_cost_usd, Some(writer_source.usd));
    assert_eq!(writer.known_cost_cny, Some(writer_source.cny));
    let reviewer = &report.roles["reviewer"];
    assert_eq!(reviewer.recorded_tasks, 2);
    assert_eq!(reviewer.usage_report_samples, None);
    assert_eq!(reviewer.input_tokens_known, None);
    assert_eq!(reviewer.output_tokens_known, None);
    assert_eq!(reviewer.known_cost_usd, None);
    assert_eq!(reviewer.known_cost_cny, None);
    assert_eq!(
        report.coverage.gaps.get("fleet_saved_session_shared"),
        Some(&1)
    );
    assert_eq!(
        report
            .coverage
            .gaps
            .get("fleet_task_without_linked_saved_session"),
        Some(&1)
    );
    assert_eq!(
        report
            .coverage
            .gaps
            .get("fleet_saved_session_not_collected"),
        Some(&1)
    );
    assert_eq!(
        report
            .coverage
            .gaps
            .get("fleet_saved_session_without_counted_usage"),
        Some(&1)
    );
    let json = serde_json::to_value(&report).expect("json");
    assert_eq!(json["roles"]["writer"]["input_tokens_known"], json!(120));
    assert_eq!(
        json["roles"]["reviewer"]["usage_report_samples"],
        Value::Null
    );
    let line = role_line("writer", writer);
    assert!(
        line.contains("usage from 1 of 2 tasks: 120 input, 30 output; USD "),
        "{line}"
    );
}

#[test]
fn fleet_role_usage_selects_highest_valid_revision_once() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    write_fleet_ledger(&workspace, &[("task-1", "reviewer", Some("sess-role"))]);
    let route = codewhale_engine::cost_status::EffectiveRouteEnvelope::capture_observed(
        codewhale_config::ProviderKind::Deepseek,
        "deepseek",
        "deepseek-chat",
        Some("https://api.deepseek.com/v1"),
        "2026-11-29T10:00:00Z".parse::<DateTime<Utc>>().unwrap(),
    );
    let source = codewhale_engine::cost_status::NativeUsageSource::capture(
        "src-lineage",
        codewhale_engine::cost_status::UsageSpendOwner::Primary,
    );
    let first = persisted_source(&source, &route, 100, 40);
    let second = persisted_source(&source, &route, 60, 20);
    assert_eq!(
        first.record.settlement.as_ref().expect("rev1").revision(),
        1
    );
    assert_eq!(
        second.record.settlement.as_ref().expect("rev2").revision(),
        2
    );
    assert_eq!(source_key(&first), source_key(&second));

    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector
        .session(
            temp.path(),
            session_with_sources("sess-role", &workspace, vec![first]),
        )
        .expect("role session");
    collector.source(second.clone()).expect("higher revision");
    collector.fleet(&workspace).expect("fleet replay");
    let report = collector.finish().expect("finish report");

    let role = &report.roles["reviewer"];
    assert_eq!(role.usage_report_samples, Some(1));
    assert_eq!(role.input_tokens_known, Some(60));
    assert_eq!(role.output_tokens_known, Some(20));
    assert_eq!(role.known_cost_usd, Some(second.usd));
    assert_eq!(role.known_cost_cny, Some(second.cny));
    let accounting = report.accounting.as_ref().expect("accounting");
    assert_eq!(accounting.input_tokens_known, 60);
    assert_eq!(accounting.known_subtotal_usd, second.usd);
    assert_eq!(report.coverage.source_conflicts, 0);
    let json = serde_json::to_value(&report).expect("json");
    assert_eq!(json["roles"]["reviewer"]["input_tokens_known"], json!(60));
    assert_eq!(json["accounting"]["input_tokens_known"], json!(60));
    assert!(role_line("reviewer", role).contains("usage from 1 of 1 tasks: 60 input, 20 output"));
}

#[test]
fn fleet_role_usage_excludes_conflicting_sources() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    write_fleet_ledger(&workspace, &[("task-1", "reviewer", Some("sess-role"))]);
    let route = codewhale_engine::cost_status::EffectiveRouteEnvelope::capture_observed(
        codewhale_config::ProviderKind::Deepseek,
        "deepseek",
        "deepseek-chat",
        Some("https://api.deepseek.com/v1"),
        "2026-11-29T10:00:00Z".parse::<DateTime<Utc>>().unwrap(),
    );
    let source = codewhale_engine::cost_status::NativeUsageSource::capture(
        "src-conflict",
        codewhale_engine::cost_status::UsageSpendOwner::Primary,
    );
    let usage = serde_json::from_value(json!({
        "input_tokens": 100,
        "output_tokens": 40
    }))
    .expect("usage");
    let raw = source.reported(&route, &usage);
    let first = UsageSourceContribution::for_record(&raw);
    let mut conflicting_raw = raw.clone();
    conflicting_raw.usage.usage.input_tokens = 70;
    let conflicting = UsageSourceContribution::for_record(&conflicting_raw);
    assert_eq!(source_key(&first), source_key(&conflicting));
    assert_ne!(first.record, conflicting.record);

    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector
        .session(
            temp.path(),
            session_with_sources("sess-role", &workspace, vec![first]),
        )
        .expect("role session");
    collector.source(conflicting).expect("conflicting source");
    collector.fleet(&workspace).expect("fleet replay");
    let report = collector.finish().expect("finish report");

    assert_eq!(report.coverage.source_conflicts, 1);
    assert_eq!(
        report
            .conflicting_source_views_not_added_to_accounting
            .len(),
        1
    );
    let role = &report.roles["reviewer"];
    assert_eq!(role.usage_report_samples, None);
    assert_eq!(role.input_tokens_known, None);
    assert_eq!(role.known_cost_usd, None);
    assert_eq!(role.known_cost_cny, None);
    assert_eq!(
        report
            .coverage
            .gaps
            .get("fleet_saved_session_without_counted_usage"),
        Some(&1)
    );
    let accounting = report.accounting.as_ref().expect("accounting");
    assert_eq!(accounting.identified_sources, 0);
    assert_eq!(accounting.known_subtotal_usd, 0.0);
}

#[test]
fn audit_compaction_records_trigger_dropped_tokens_cost_and_project_skip() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let event = json!({
        "ts": "2026-11-29T12:00:00Z",
        "event": "compaction.completed",
        "details": {
            "session_id": "sess-1",
            "thread_id": "thread-1",
            "compaction_id": "cmp-1",
            "trigger": "manual",
            "path": "summary",
            "messages_before": 40,
            "messages_after": 12,
            "estimated_tokens_before": 9000,
            "estimated_tokens_after": 2500,
            "summarizer_usage": { "input_tokens": 50000, "output_tokens": 1200 },
            "summarizer_cost_usd": 0.25,
            "summarizer_cost_cny": 1.75
        }
    });
    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector.audit_compaction(&event).expect("first audit");
    collector.audit_compaction(&event).expect("duplicate audit");
    let report = collector.finish().expect("finish report");
    let compaction = &report.compaction;
    assert_eq!(compaction.completed_items, 1);
    assert_eq!(compaction.before_messages_known, Some(40));
    assert_eq!(compaction.after_messages_known, Some(12));
    assert_eq!(compaction.summarizer_input_tokens_known, Some(50000));
    assert_eq!(compaction.summarizer_output_tokens_known, Some(1200));
    assert_eq!(compaction.summarizer_usage_samples, 1);
    assert_eq!(compaction.attributable_cost_usd, Some(0.25));
    assert_eq!(compaction.attributable_cost_cny, Some(1.75));
    assert_eq!(compaction.history_tokens_dropped, Some(6500));
    assert_eq!(compaction.history_tokens_dropped_samples, 1);
    assert_eq!(compaction.triggers.get("manual"), Some(&1));
    assert_eq!(compaction.trigger_samples, 1);
    let json = serde_json::to_value(compaction).expect("json");
    assert_eq!(json["history_tokens_dropped"], json!(6500));
    assert_eq!(json["attributable_cost_usd"], json!(0.25));
    assert_eq!(json["triggers"]["manual"], json!(1));
    let line = compaction_line(compaction);
    assert!(
        line.contains("Compaction: 1 completed observations"),
        "{line}"
    );
    assert!(
        line.contains("triggers {\"manual\":1} (1 observed)"),
        "{line}"
    );
    assert!(
        line.contains("summarizer 50000 input / 1200 output tokens (1 measured)"),
        "{line}"
    );
    assert!(
        line.contains("attributable cost USD 0.250000, CNY 1.750000"),
        "{line}"
    );
    assert!(
        line.contains("history tokens dropped 6500 (1 measured)"),
        "{line}"
    );

    let project_args = MetricsArgs {
        project: Some(workspace),
        ..Default::default()
    };
    let mut collector = Collector::new(&project_args);
    collector.matched_session_ids.insert("sess-1".to_string());
    collector.audit_compaction(&event).expect("project audit");
    let report = collector.finish().expect("project report");
    assert_eq!(report.compaction.attributable_cost_usd, None);
    assert_eq!(report.compaction.attributable_cost_cny, None);
    assert_eq!(report.compaction.summarizer_input_tokens_known, Some(50000));
    let line = compaction_line(&report.compaction);
    assert!(
        line.contains("attributable cost USD unknown, CNY unknown"),
        "{line}"
    );
}

#[test]
fn audit_compaction_cost_is_unknown_per_currency_without_authoritative_prices() {
    let event = |id: &str, usd: Value, cny: Value| {
        json!({
            "ts": "2026-11-29T12:00:00Z",
            "event": "compaction.completed",
            "details": {
                "session_id": "sess-1",
                "compaction_id": id,
                "trigger": "auto",
                "path": "summary",
                "summarizer_usage": { "input_tokens": 100, "output_tokens": 10 },
                "summarizer_cost_usd": usd,
                "summarizer_cost_cny": cny
            }
        })
    };
    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector
        .audit_compaction(&event("cmp-1", json!(0.125), Value::Null))
        .expect("single currency audit");
    let report = collector.finish().expect("finish report");
    assert_eq!(report.compaction.attributable_cost_usd, Some(0.125));
    assert_eq!(report.compaction.attributable_cost_cny, None);
    let line = compaction_line(&report.compaction);
    assert!(
        line.contains("attributable cost USD 0.125000, CNY unknown"),
        "{line}"
    );
    assert!(
        line.contains("history tokens dropped unknown (0 measured)"),
        "{line}"
    );

    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector
        .audit_compaction(&event("cmp-1", json!(0.125), Value::Null))
        .expect("first audit");
    collector
        .audit_compaction(&event("cmp-2", json!(0.25), json!(0.50)))
        .expect("second audit");
    let report = collector.finish().expect("mixed currency report");
    assert_eq!(report.compaction.attributable_cost_usd, Some(0.375));
    assert_eq!(report.compaction.attributable_cost_cny, None);
    assert!(
        compaction_line(&report.compaction).contains("attributable cost USD 0.375000, CNY unknown")
    );

    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    collector
        .audit_compaction(&event("cmp-legacy", Value::Null, Value::Null))
        .expect("legacy audit");
    let report = collector.finish().expect("legacy report");
    assert_eq!(report.compaction.attributable_cost_usd, None);
    assert_eq!(report.compaction.attributable_cost_cny, None);
    assert!(
        compaction_line(&report.compaction).contains("attributable cost USD unknown, CNY unknown")
    );
}

#[test]
fn compaction_line_and_tool_line_keep_missing_values_unknown() {
    let line = compaction_line(&CompactionReport::default());
    assert!(line.contains("triggers unknown (0 observed)"), "{line}");
    assert!(
        line.contains("messages unknown before / unknown after"),
        "{line}"
    );
    assert!(
        line.contains("summarizer unknown input / unknown output tokens (0 measured)"),
        "{line}"
    );
    assert!(
        line.contains("attributable cost USD unknown, CNY unknown"),
        "{line}"
    );
    assert!(
        line.contains("history tokens dropped unknown (0 measured)"),
        "{line}"
    );
    let tool = ToolReport {
        identified_executions: 1,
        unknown_outcomes: 1,
        output_shape_unknown_executions: 1,
        ..Default::default()
    };
    let line = tool_line("read_file", &tool);
    assert!(
        line.contains("truncated unknown; spooled unknown"),
        "{line}"
    );
    assert!(
        line.contains("failure rate unknown; top error unknown"),
        "{line}"
    );
    assert!(
        line.contains("retained-text token estimate unknown (0 samples)"),
        "{line}"
    );
}

#[test]
fn tool_report_shows_truncated_share_failure_rate_and_top_error_parity() {
    let args = MetricsArgs::default();
    let mut collector = Collector::new(&args);
    let root = Path::new("runtime");
    collector.turns.insert(
        scoped(root, "turn_1"),
        TurnScope {
            workspace: None,
            inherited: false,
        },
    );
    collector
        .item(
            root,
            runtime_tool_item(
                "item_ok",
                TurnItemLifecycleStatus::Completed,
                Some("ok output"),
                json!({
                    "tool_name": "exec_shell",
                    "execution_id": "exec_ok",
                    "tool_use_id": "exec_ok",
                    "tool_result_for": "exec_ok",
                    "is_error": false,
                    "truncated": true,
                    "spooled": true,
                    "original_byte_count": 2048
                }),
            ),
        )
        .expect("ok item");
    collector
        .item(
            root,
            runtime_tool_item(
                "item_fail",
                TurnItemLifecycleStatus::Failed,
                Some("No such file or directory"),
                json!({
                    "tool_name": "exec_shell",
                    "execution_id": "exec_fail",
                    "tool_use_id": "exec_fail",
                    "tool_result_for": "exec_fail",
                    "is_error": true,
                    "truncated": false,
                    "spooled": false
                }),
            ),
        )
        .expect("failed item");
    collector
        .item(
            root,
            runtime_tool_item(
                "item_unknown",
                TurnItemLifecycleStatus::Completed,
                Some("maybe"),
                json!({
                    "tool_name": "exec_shell",
                    "execution_id": "exec_unknown",
                    "tool_result_for": "exec_unknown"
                }),
            ),
        )
        .expect("unknown item");
    let report = collector.finish().expect("finish report");
    let tool = &report.tools["exec_shell"];
    assert_eq!(tool.identified_executions, 3);
    assert_eq!(tool.successful_executions, 1);
    assert_eq!(tool.failed_executions, 1);
    assert_eq!(tool.unknown_outcomes, 1);
    assert_eq!(tool.truncated_known_samples, 2);
    assert_eq!(tool.spooled_known_samples, 2);
    assert_eq!(tool.truncated_samples, 1);
    assert_eq!(tool.spooled_samples, 1);
    assert_eq!(tool.truncated_share_percent, Some(50.0));
    assert_eq!(tool.spooled_share_percent, Some(50.0));
    assert_eq!(tool.failure_rate_percent, Some(50.0));
    assert_eq!(tool.failure_categories.get("missing_dependency"), Some(&1));
    assert_eq!(
        tool.top_failure_category.as_deref(),
        Some("missing_dependency")
    );
    assert_eq!(tool.output_shape_unknown_executions, 1);
    assert_eq!(tool.original_output_bytes_known, Some(2048));
    let json = serde_json::to_value(tool).expect("json");
    assert_eq!(json["truncated_share_percent"], json!(50.0));
    assert_eq!(json["spooled_share_percent"], json!(50.0));
    assert_eq!(json["failure_rate_percent"], json!(50.0));
    assert_eq!(json["top_failure_category"], json!("missing_dependency"));
    let line = tool_line("exec_shell", tool);
    assert!(line.contains("truncated 1 of 2 known (50.0%)"), "{line}");
    assert!(line.contains("spooled 1 of 2 known (50.0%)"), "{line}");
    assert!(
        line.contains("failure rate 50.0% (1 of 2 judged)"),
        "{line}"
    );
    assert!(line.contains("top error missing_dependency"), "{line}");
}

#[test]
fn latest_prepared_components_use_actual_capture_time_and_numeric_fields_only() {
    let root = Path::new("runtime");
    let args = MetricsArgs {
        since: Some("2026-11-29T10:00:00Z".parse().unwrap()),
        ..Default::default()
    };
    let mut collector = Collector::new(&args);
    collector.turns.insert(
        scoped(root, "turn"),
        TurnScope {
            workspace: None,
            inherited: false,
        },
    );
    let mut metadata = session_with_sources("id", root, vec![]);
    let receipt = |time| {
        json!({
            "prepared_at": time, "step": 1, "tool_schema_json_bytes": null,
            "tokens": {"system":2, "tool_schemas":0, "history":5, "tool_results":0, "reasoning":0, "framing":60},
            "prompt":"private message"
        })
    };
    metadata.cost.latest_prepared_request =
        Some(serde_json::from_value(receipt("2026-11-29T09:59:00Z")).unwrap());
    collector.session(root, metadata.clone()).unwrap();
    assert!(
        collector
            .report
            .latest_prepared_request_components
            .is_none()
    );
    let event = |prepared, terminal| RuntimeEventRecord {
        schema_version: 1,
        seq: 1,
        timestamp: "2026-11-29T10:04:00Z".parse().unwrap(),
        thread_id: "thread".into(),
        turn_id: Some("turn".into()),
        item_id: None,
        event: "model.tools.snapshot".into(),
        payload: json!({"snapshot":{"capture_source":"prepared model-client request","terminal":terminal,"payload_json_bytes":34,"tools":["private message"]}, "prepared_input":prepared}),
    };
    collector
        .event(root, event(Value::Null, Value::Null))
        .unwrap();
    assert!(
        collector
            .report
            .latest_prepared_request_components
            .as_ref()
            .unwrap()
            .line()
            .contains("34 JSON bytes")
    );
    metadata.cost.latest_prepared_request =
        Some(serde_json::from_value(receipt("2026-11-29T10:05:00Z")).unwrap());
    collector.session(root, metadata).unwrap();
    collector
        .event(root, event(receipt("2026-11-29T10:02:00Z"), json!({})))
        .unwrap();
    let saved = serde_json::to_value(&collector.report.latest_prepared_request_components).unwrap();
    assert_eq!(saved["prepared_at"], "2026-11-29T10:05:00Z");
    collector
        .event(root, event(receipt("2026-11-29T10:06:00Z"), Value::Null))
        .unwrap();
    let report = collector.finish().unwrap();
    let latest = report.latest_prepared_request_components.unwrap();
    assert!(latest.line().contains("67 total"));
    let row = serde_json::to_value(latest).unwrap();
    assert_eq!(row["prepared_at"], "2026-11-29T10:06:00Z");
    assert_eq!(row["tokens"]["tool_results"], 0);
    assert!(!row.to_string().contains("private message"));
}

#[test]
fn exact_retries_require_same_turn_arguments_and_judged_outcomes() {
    let args = MetricsArgs::default();
    let root = Path::new("workspace");
    let call = |id, arg| json!({"role":"assistant","content":[{"type":"tool_use","name":"read","execution_id":id,"input":{"path":arg}}]});
    let result = |id, error, text| json!({"role":"user","content":[{"type":"tool_result","execution_id":id,"content":text,"is_error":error}]});
    let transcript = json!({"messages":[
        call("a","private path"), result("a",json!(true),"private error"),
        call("other","unrelated"), result("other",json!(false),"ok"),
        call("b","private path"), result("b",json!(true),"private error"),
        call("c","private path"), result("c",json!(false),"ok"),
        call("d","private path"), result("d",json!(true),"different"),
        call("e","private path"), result("e",json!(true),"changed"),
        {"role":"user","content":[{"type":"text","text":"new turn"}]},
        call("f","private path"), result("f",json!(false),"ok"),
        call("g","private path"), result("g",json!(true),"unknown next"),
        call("h","private path"), result("h",Value::Null,"ok"),
        call("i","private path"), result("i",json!(false),"ok")
    ]});
    let mut collector = Collector::new(&args);
    for _ in 0..2 {
        collector.session_tools(&transcript, root).unwrap();
    }
    let report = collector.finish().unwrap();
    let tool = &report.tools["read"];
    assert_eq!(tool.exact_error_signature_retry_samples, 2);
    assert_eq!(tool.exact_error_signature_recoveries, 1);
    assert_eq!(tool.exact_error_signature_recovery_rate, Some(0.5));
    assert_eq!(tool.most_frequent_exact_failure_count, Some(2));
    assert!(tool_line("read", tool).contains("50.0% (1 of 2 judged)"));
    assert!(!serde_json::to_string(&report).unwrap().contains("private"));
    let mut collector = Collector::new(&args);
    collector.session_tools(&transcript, root).unwrap();
    collector
        .tool(
            Some("b"),
            ToolObservation {
                name: "read".into(),
                outcome: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        collector.finish().unwrap().tools["read"].exact_error_signature_recovery_rate,
        None
    );
}

#[test]
fn exact_recovery_skips_unlinked_attempts_and_conflicting_copies() {
    let args = MetricsArgs::default();
    let root = Path::new("workspace");
    let call = |id: Option<&str>, path| json!({"role":"assistant","content":[{"type":"tool_use","name":"read","execution_id":id,"input":{"path":path}}]});
    let result = |id, error| json!({"role":"user","content":[{"type":"tool_result","execution_id":id,"is_error":error,"content":"result"}]});
    for unlinked in [true, false] {
        let mut collector = Collector::new(&args);
        let mut messages = vec![call(Some("a"), "x"), result("a", true)];
        if unlinked {
            messages.push(call(None, "x"));
        }
        messages.extend([call(Some("c"), "x"), result("c", false)]);
        collector
            .session_tools(&json!({"messages": messages}), root)
            .unwrap();
        if !unlinked {
            collector
                .session_tools(
                    &json!({"messages":[call(Some("c"),"y"),result("c",false)]}),
                    root,
                )
                .unwrap();
        }
        assert_eq!(
            collector.finish().unwrap().tools["read"].exact_error_signature_retry_samples,
            0
        );
    }
}
