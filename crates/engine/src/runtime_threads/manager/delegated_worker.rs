use super::{StartTurnRequest, ThreadOrigin, ThreadRecord};

fn is_delegated(origin: Option<ThreadOrigin>) -> bool {
    matches!(
        origin,
        Some(ThreadOrigin::FleetWorker | ThreadOrigin::Subagent)
    )
}

pub(super) fn engine_disallowed_tools(thread: &ThreadRecord) -> Option<Vec<String>> {
    disallowed_tools(
        thread.origin,
        thread.allowed_tools.as_deref(),
        &thread.disallowed_tools,
    )
}

fn disallowed_tools(
    origin: Option<ThreadOrigin>,
    allowed_tools: Option<&[String]>,
    disallowed_tools: &[String],
) -> Option<Vec<String>> {
    let mut denied = disallowed_tools.to_vec();
    if is_delegated(origin) {
        for name in codewhale_tools::names::ungranted_interactive_tools(allowed_tools) {
            if !denied.iter().any(|rule| rule.eq_ignore_ascii_case(&name)) {
                denied.push(name);
            }
        }
    }
    (!denied.is_empty()).then_some(denied)
}

pub(super) fn keep_worker_route(req: &mut StartTurnRequest, thread: &ThreadRecord) {
    keep_route(req, thread.origin, thread.allowed_tools.as_deref());
}

fn keep_route(
    req: &mut StartTurnRequest,
    origin: Option<ThreadOrigin>,
    allowed_tools: Option<&[String]>,
) {
    if !is_delegated(origin) {
        return;
    }
    req.model = None;
    req.model_provider = None;
    req.model_provider_id = None;
    req.reasoning_effort = None;
    if let (Some(requested), Some(granted)) = (req.allowed_tools.as_mut(), allowed_tools) {
        requested.retain(|tool| {
            granted
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(tool))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    #[test]
    fn delegated_threads_deny_interactive_tools_their_tools_list_does_not_name() {
        for origin in [ThreadOrigin::Subagent, ThreadOrigin::FleetWorker] {
            let inherited = disallowed_tools(Some(origin), None, &tools(&["bash"])).unwrap();
            assert_eq!(
                inherited,
                tools(&["bash", "request_user_input", "request_plugin_install"])
            );
            let granted = tools(&["read", "request_user_input"]);
            let named = disallowed_tools(Some(origin), Some(&granted), &[]).unwrap();
            assert_eq!(named, tools(&["request_plugin_install"]));
        }
        for origin in [
            None,
            Some(ThreadOrigin::Conversation),
            Some(ThreadOrigin::FleetCoordinator),
            Some(ThreadOrigin::Automation),
        ] {
            assert_eq!(disallowed_tools(origin, None, &[]), None);
        }
    }

    #[test]
    fn messaging_a_delegated_thread_keeps_its_route_and_only_narrows_tools() {
        let request = || StartTurnRequest {
            prompt: "continue".into(),
            model: Some("client-model".into()),
            model_provider: Some("openai".into()),
            model_provider_id: Some("openai".into()),
            reasoning_effort: Some("max".into()),
            allowed_tools: Some(tools(&["read", "write", "request_user_input"])),
            ..Default::default()
        };
        let granted = tools(&["read", "grep_files"]);
        let mut req = request();
        keep_route(&mut req, Some(ThreadOrigin::Subagent), Some(&granted));
        assert_eq!(req.model, None);
        assert_eq!(req.model_provider, None);
        assert_eq!(req.model_provider_id, None);
        assert_eq!(req.reasoning_effort, None);
        assert_eq!(req.allowed_tools, Some(tools(&["read"])));

        let mut conversation = request();
        keep_route(
            &mut conversation,
            Some(ThreadOrigin::Conversation),
            Some(&granted),
        );
        assert_eq!(conversation.model.as_deref(), Some("client-model"));
        assert_eq!(conversation.reasoning_effort.as_deref(), Some("max"));
        assert_eq!(conversation.allowed_tools, request().allowed_tools);
    }
}
