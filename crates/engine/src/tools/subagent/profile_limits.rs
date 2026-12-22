use super::{SpawnRequest, SpawnWriteAuthority, SubAgentRuntime, ToolError};
use crate::fleet::profile::AgentProfile;
use codewhale_agent_contract::role::FleetRole;

pub(super) fn narrow_request(
    request: &mut SpawnRequest,
    member: &AgentProfile,
) -> Result<(), ToolError> {
    if !member.profile.permissions.read_only {
        return Ok(());
    }
    let asks_to_write = request
        .write_authority
        .is_some_and(|authority| authority != SpawnWriteAuthority::ReadOnly);
    if asks_to_write || (request.agent_type_named && request.agent_type == FleetRole::Builder) {
        return Err(ToolError::invalid_input(format!(
            "profile '{}' sets tools.posture = \"read-only\", so its agent cannot write; remove the builder type and the write authority from this call, or choose another profile",
            member.id
        )));
    }
    request.write_authority = Some(SpawnWriteAuthority::ReadOnly);
    Ok(())
}

pub(super) fn narrow_runtime(runtime: &mut SubAgentRuntime, member: Option<&AgentProfile>) {
    let Some(member) = member else {
        return;
    };
    let role = crate::fleet::worker_runtime::roster_member_agent_type(member);
    member.narrow_runtime(&role, &mut runtime.worker_profile);
    if denies_shell(Some(member)) {
        runtime.allow_shell = false;
    }
}

pub(super) fn denies_shell(member: Option<&AgentProfile>) -> bool {
    member.is_some_and(|member| member.profile.permissions.deny_shell)
}
