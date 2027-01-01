use crate::remote_control::{CAPABILITIES, RUNTIME_CHAT_RELAY_PROTOCOL};
use serde_json::{Value, json};

pub(in crate::remote_control) fn fixture_connection_response() -> Value {
    json!({
        "runner": {
            "id": "runner_fixture",
            "userId": "account_fixture",
            "deviceId": "device_fixture",
            "targetRef": "target_fixture",
            "displayLabel": "private-project",
            "runtimeVersion": "0.9.6",
            "runtimeCommit": "a".repeat(40),
            "capabilities": CAPABILITIES,
            "controlPath": "outbound_relay",
            "status": "active",
            "active": true,
            "capacity": 1,
            "lastHeartbeatAt": "2026-08-08T12:00:00.000Z",
            "expiresAt": "2026-08-08T12:01:30.000Z",
            "revokedAt": "",
            "createdAt": "2026-08-08T12:00:00.000Z",
            "updatedAt": "2026-08-08T12:00:00.000Z"
        },
        "attachment": {
            "runId": "run_fixture",
            "workspaceId": "workspace_fixture",
            "runtimeCursor": 41,
            "snapshotPresent": false,
            "runtimeChatRelayProtocol": RUNTIME_CHAT_RELAY_PROTOCOL,
            "runtimeChatRelayChallenge": "a".repeat(32)
        }
    })
}
