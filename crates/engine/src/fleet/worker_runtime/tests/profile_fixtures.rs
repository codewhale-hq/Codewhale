use crate::fleet::profile::AgentProfile;
use codewhale_protocol::fleet::FleetTaskWorkerProfile;

pub(super) fn worker_profile(
    agent_profile: Option<&str>,
    role: Option<&str>,
    loadout: Option<&str>,
    model_class: Option<&str>,
    model: Option<&str>,
    tools: Vec<&str>,
) -> FleetTaskWorkerProfile {
    FleetTaskWorkerProfile {
        agent_profile: agent_profile.map(str::to_string),
        role: role.map(str::to_string),
        loadout: loadout.map(str::to_string),
        model_class: model_class.map(str::to_string),
        model: model.map(str::to_string),
        tool_profile: None,
        tools: tools.into_iter().map(str::to_string).collect(),
        capabilities: Vec::new(),
        ..Default::default()
    }
}

pub(super) fn agent_profile(
    id: &str,
    role: &str,
    instructions: Option<&str>,
    loadout: codewhale_config::FleetLoadout,
) -> AgentProfile {
    AgentProfile {
        native_preset: None,
        id: id.to_string(),
        display_name: Some(format!("{role} profile")),
        description: Some(format!("{role} description")),
        requires: Vec::new(),
        profile: codewhale_config::FleetProfile {
            slot: codewhale_config::FleetSlot::from_name(role),
            role: codewhale_config::FleetRole {
                name: role.to_string(),
                description: Some(format!("{role} role")),
                instructions: instructions.map(str::to_string),
            },
            loadout,
            model: None,
            provider: None,
            reasoning_effort: None,
            external_agent: None,
            external_agent_transport: None,
            permissions: codewhale_config::FleetProfilePermissions::default(),
            delegation: codewhale_config::FleetDelegationHints::default(),
        },
        source: std::path::PathBuf::from(format!("{id}.toml")),
        origin: crate::fleet::roster::ProfileOrigin::Workspace,
        plugin_authority: None,
    }
}
