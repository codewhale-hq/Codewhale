use super::normalize_bundle_key;

pub(super) fn is_machine_bound_top_level_key(key: &str) -> bool {
    key.split('.')
        .next()
        .map(normalize_bundle_key)
        .is_some_and(|root| {
            matches!(
                root.as_str(),
                // Trust posture: a bundle must not widen what the agent may
                // run or approve on the receiving machine.
                "allow_shell"
                    | "approval_policy"
                    | "sandbox_mode"
                    | "sandbox_network_access"
                    | "yolo"
                    // Machine-local read-denylist paths.
                    | "sandbox_denied_read_paths"
                    | "sandbox_read_denylist_defaults"
                    | "sandbox_read_denylist_exempt"
                    // Local executables, outbound event sinks, and control
                    // endpoints.
                    | "control_socket"
                    | "extension_host"
                    | "external_agents"
                    | "extras"
                    | "lifecycle_outbox"
                    | "auto_review"
                    | "hooks"
                    | "instructions"
                    | "managed_config_path"
                    | "project_instruction_imports"
                    | "projects"
                    | "requirements_path"
                    | "route_preferences_version"
                    | "route_preferences_migration"
                    | "runtime_api"
                    | "workspace"
            )
        })
}

pub(super) fn child_path(parent: &str, key: &str) -> String {
    if parent.is_empty() {
        key.to_string()
    } else {
        format!("{parent}.{key}")
    }
}

pub(super) fn path_below<'a>(parent: &str, child: &'a str) -> &'a str {
    if normalize_bundle_key(parent) == "profiles" {
        ""
    } else {
        child
    }
}
