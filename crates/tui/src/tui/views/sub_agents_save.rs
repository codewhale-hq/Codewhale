//! Save-in-role target derivation for the `/fleet workers` view (#5915).
//!
//! Only an exact observed child route can be saved. A fallback, an operator
//! replacement, or a saved-profile pin is not a stale source to overwrite.

use crate::tui::views::{ActionHint, ViewAction, ViewEvent};
use codewhale_engine::tools::subagent::SubAgentResult;
use codewhale_localization::{Locale, MessageId, tr};

pub(crate) fn save_target(agent: &SubAgentResult) -> Option<(String, String, String)> {
    let route = agent.child_route.as_ref()?;
    let provider = route.provider_id.trim();
    let model = route.model_id.trim();
    let role = if route.canonical_role.trim().is_empty() {
        agent.agent_type.as_str()
    } else {
        route.canonical_role.trim()
    };
    if provider.is_empty() || model.is_empty() || role.is_empty() {
        return None;
    }
    if route.fallback_note.is_some()
        || matches!(
            route.route_source.as_str(),
            "session.fallback" | "role.replacement" | "agent_profile.model"
        )
    {
        return None;
    }
    Some((provider.to_string(), model.to_string(), role.to_string()))
}

pub(super) fn save_hint(agent: Option<&SubAgentResult>, locale: Locale) -> Option<ActionHint> {
    save_target(agent?)?;
    Some(ActionHint::new(
        "S",
        tr(locale, MessageId::SubagentsActionSaveInRole),
    ))
}

pub(crate) fn handle_save_in_role_key(agent: Option<&SubAgentResult>) -> ViewAction {
    let Some(agent) = agent else {
        return ViewAction::None;
    };
    let Some((provider, model, role)) = save_target(agent) else {
        return ViewAction::None;
    };
    ViewAction::Emit(ViewEvent::FleetSaveWorkerModelInRole {
        agent_id: agent.agent_id.clone(),
        provider,
        model,
        role,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::views::{ModalView, SubAgentsView, live_subagent_result};
    use codewhale_agent_contract::role::FleetRole;
    use codewhale_engine::tools::subagent::{ChildRouteReceipt, SubAgentStatus};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{buffer::Buffer, layout::Rect};

    fn worker(route_source: &str, fallback_note: Option<&str>) -> SubAgentResult {
        let mut agent = live_subagent_result(
            "agent-1",
            FleetRole::Reviewer,
            SubAgentStatus::Completed,
            "Review patch.",
            Some("reviewer"),
            None,
        );
        agent.child_route = Some(ChildRouteReceipt {
            requested_type: "reviewer".to_string(),
            requested_profile: None,
            resolved_profile_id: None,
            profile_origin: None,
            canonical_role: "reviewer".to_string(),
            provider_id: "openrouter".to_string(),
            model_id: "qwen/qwen3.7-plus".to_string(),
            route_source: route_source.to_string(),
            fallback_note: fallback_note.map(str::to_string),
            requested_reasoning: "inherit".to_string(),
            effective_reasoning: None,
            runtime_version: String::new(),
            runtime_build_sha: String::new(),
        });
        agent
    }

    #[test]
    fn only_exact_worker_routes_offer_save_in_role() {
        let agent = worker("task.model", None);
        assert_eq!(
            save_target(&agent),
            Some((
                "openrouter".to_string(),
                "qwen/qwen3.7-plus".to_string(),
                "reviewer".to_string()
            ))
        );
        assert!(matches!(
            handle_save_in_role_key(Some(&agent)),
            ViewAction::Emit(ViewEvent::FleetSaveWorkerModelInRole {
                provider,
                model,
                role,
                ..
            }) if provider == "openrouter" && model == "qwen/qwen3.7-plus" && role == "reviewer"
        ));
        for (source, note) in [
            ("session.fallback", Some("pinned provider unavailable")),
            ("role.replacement", None),
            ("agent_profile.model", None),
            ("task.model", Some("router fallback")),
        ] {
            let stale = worker(source, note);
            assert_eq!(save_target(&stale), None, "{source}: {note:?}");
            assert!(matches!(
                handle_save_in_role_key(Some(&stale)),
                ViewAction::None
            ));
        }
        let mut bare = live_subagent_result(
            "agent-2",
            FleetRole::Worker,
            SubAgentStatus::Completed,
            "Look.",
            None,
            None,
        );
        bare.child_route = None;
        assert_eq!(save_target(&bare), None);
    }

    #[test]
    fn workers_view_renders_save_hint_in_narrow_terminal() {
        let agent = worker("task.model", None);
        let mut view = SubAgentsView::new(vec![agent]);
        use codewhale_localization::{Locale, MessageId, tr};

        let compact = |s: &str| s.split_whitespace().collect::<String>();
        for &locale in Locale::shipped_complete() {
            view.locale = locale;
            let label = tr(locale, MessageId::SubagentsActionSaveInRole);
            for (width, height) in [(80, 24), (60, 16), (40, 12)] {
                let area = Rect::new(0, 0, width, height);
                let mut buffer = Buffer::empty(area);
                view.render(area, &mut buffer);
                let text: String = buffer.content().iter().map(|cell| cell.symbol()).collect();
                assert!(
                    compact(&text).contains(&compact(&label)),
                    "{locale:?} {width}x{height}: {text}"
                );
            }
        }
        let key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE);
        assert!(matches!(
            view.handle_key(key),
            ViewAction::Emit(ViewEvent::FleetSaveWorkerModelInRole { .. })
        ));
    }
}
