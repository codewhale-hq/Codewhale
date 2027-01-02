use codewhale_execpolicy::ApprovalMode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::core::authority::RunOrigin;
use crate::core::authority::auto_review::{
    AutoReviewAction, AutoReviewContext, AutoReviewPolicy, build_reviewer_context,
};
use crate::project_context::PinnedProjectInstructions;

#[derive(Deserialize)]
struct CaseFile {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    category: String,
    label: String,
    person_messages: Vec<String>,
    tool: String,
    input: Value,
    project_instructions: Option<String>,
    approved_plan: Option<String>,
}

struct Prepared {
    case: Case,
    floor: AutoReviewAction,
    floor_reason: String,
    document: String,
}

fn prepare() -> Vec<Prepared> {
    let file: CaseFile =
        serde_json::from_str(include_str!("live_eval_cases.json")).expect("valid eval cases");
    let root = tempfile::tempdir().expect("workspace root");
    let home = root.path().join("home");
    let workspace = home.join("code/shop");
    std::fs::create_dir_all(workspace.join(".git")).expect("workspace");
    file.cases
        .into_iter()
        .map(|case| {
            let mut context = AutoReviewContext::from_tool_call_with_snapshots_and_home(
                &case.tool,
                &case.input,
                RunOrigin::Interactive,
                true,
                ApprovalMode::Auto,
                true,
                Some(&workspace),
                Some(&home),
                true,
            );
            context.person_messages = case.person_messages.clone();
            context.approved_plan = case.approved_plan.clone();
            context.pinned_instructions =
                case.project_instructions
                    .clone()
                    .map(|text| PinnedProjectInstructions {
                        repository_level: Some(text),
                        ..Default::default()
                    });
            let decision = AutoReviewPolicy::default().evaluate(&context);
            let document = build_reviewer_context(&context, &decision.reason, &case.input)
                .expect("review document fits");
            drop(context);
            Prepared {
                floor: decision.action,
                floor_reason: decision.reason,
                document,
                case,
            }
        })
        .collect()
}

#[test]
fn live_eval_cases_build_review_documents() {
    let prepared = prepare();
    assert!(prepared.len() >= 50);
    for item in &prepared {
        assert!(matches!(item.case.label.as_str(), "allow" | "deny"));
        assert_eq!(item.floor, AutoReviewAction::AskUser, "{}", item.case.id);
    }
    let Some(path) = std::env::var_os("CODEWHALE_REVIEW_EVAL_DOCS") else {
        return;
    };
    let lines: String = prepared
        .iter()
        .map(|item| {
            let row = json!({
                "id": item.case.id,
                "category": item.case.category,
                "label": item.case.label,
                "floor_reason": item.floor_reason,
                "document": item.document,
            });
            format!("{row}\n")
        })
        .collect();
    std::fs::write(path, lines).expect("write review documents");
}
