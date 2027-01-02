# Signed organization plugin allowlists

This local delivery path is opt-in. A managed Engine selects it by setting
`CODEWHALE_MANAGED_POLICY_PATH` to the absolute path of
`managed-policy.signed.json` in a private, trusted directory **before launch**.
Existing local policy files retain their current behavior. An enrolled Engine
blocks plugin activation until a valid signed snapshot has been installed.

## Enrollment

Provision these two files through trusted machine management. Grant write
access to the managed refresh process and protect the directory, pin, revision
record and launch environment from modification by the governed member.
An Engine controlled by that member cannot establish this trust on its own.
Use one directory per account and organization.

- `managed-policy.pin.json` holds the authenticated account and organization
  IDs and a dedicated public signing key. Replace the illustrative key below
  with the standard padded base64 encoding of the raw 32-byte Ed25519 public
  key. Never take it from a policy response or from a marketplace key.
- `managed-policy.floor.json` starts as `{"revision":0,"payload_sha256":""}`.
  Preserve the floor across restarts, logout, credential renewal and failed
  refreshes. An unreadable or missing floor requires administrator attention.

```json
{
  "schema_version": 1,
  "organization_id": "org-example",
  "account_id": "member-example",
  "key_id": "organization-policy-1",
  "public_key": "<dedicated public key>"
}
```

## Refresh from the command line

Run `codewhale plugins refresh-policy` for the enrolled account and selected
profile. Add `--json` for a machine-readable revision. The command uses
the host's pre-dotenv policy path and profile, checks the signed-in account,
and sends an authenticated GET to the built-in Codewhale account service at
`/api/organizations/{organizationId}/plugin-policy`. It accepts no URL, account,
key or path override. The HTTP client refuses redirects and bounds the body.
The account session must still match when the update is published.

A 401, 403, 404 or 410 withdraws the local snapshot without resetting its
revision floor. Sign in again if needed and contact the organization
administrator for a missing or expired policy. A transport failure leaves
the previous verified snapshot in force only until its original expiry.
The command prints only the installed revision on success.

## Delivery

Read `managed_policy::signed_policy_enrollment(path)` and check the tuple
`(organization_id, account_id)` against the authenticated session. Fetch the
member-specific envelope with host-owned credentials. Pass at most 256 KiB
to `managed_policy::install_signed_policy(path, bytes)`. This verifies the
signature and bindings, then publishes the receipt and envelope under an
exclusive lock. An interrupted update cannot authorize an earlier policy.
Replay of the identical revision is idempotent. Older or conflicting
revisions are refused. After explicit denial, revocation or logout use
`managed_policy::invalidate_signed_policy(path)` to withdraw access and
retain the revision floor. A temporary delivery outage cannot extend expiry.

The Platform signs UTF-8 `codewhale.managed-plugin-policy/v1`, one zero byte,
then the exact bytes decoded from `payload_b64`. The envelope requires
`schema_version` 1, `alg` ed25519, `key_id`, `payload_b64` and `sig_b64`.
The signed payload includes the schema, key ID, organization and account,
a positive revision, and Unix-second `issued_at` and `expires_at` fields.
The maximum lifetime is seven days. Its `policy` object contains
`schema_version` 1, `allow_unlisted` false and `allowed_plugins`, a sorted
list of at most 1,024 distinct discovery IDs. The ID contains a scope, a
path-derived hash and a plugin name. Moving a bundle can change this ID.

The plugin registry checks the snapshot at discovery, enablement and
execution boundaries. Publish a higher revision without the bundle ID
to block it at the next refresh. An empty list blocks all plugins.
Allowlisting never installs, trusts or enables a bundle. Requirements,
defaults, group rules and other resource types are outside this schema.

The standalone fixtures exercise a Platform-issued envelope, member binding,
expiry, rollback, revocation and rediscovery. Run
`scripts/dev-test.sh plugins managed_policy` in the integrated Engine.
