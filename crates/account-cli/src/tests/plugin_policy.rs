use super::*;
use crate::plugin_policy::deliver;
use std::cell::Cell;

#[test]
fn member_refresh_matches_profile_account_and_signed_policy_endpoint() {
    let (secrets, _) = test_secrets();
    let transport = FakeTransport::new(vec![response(200, json!({"fixture":true}))]);
    let client = CloudClient::new(&transport, &secrets, "work", DEFAULT_API_BASE);
    client
        .save_auth(auth("fixture-access", "fixture-refresh", "member"))
        .unwrap();
    let other = CloudClient::new(&transport, &secrets, "other", DEFAULT_API_BASE);
    for (source, org, actor) in [
        (&other, "org-a", "member"),
        (&client, "org-a", "other"),
        (&client, "../other", "member"),
    ] {
        assert!(deliver(source, org, actor, |_| panic!(), || panic!()).is_err());
    }
    assert!(transport.requests().is_empty());
    let revision = deliver(
        &client,
        "org-a",
        "member",
        |body| {
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(body).unwrap(),
                json!({"fixture":true})
            );
            Ok(7)
        },
        || panic!(),
    )
    .unwrap();
    assert_eq!(revision, 7);
    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, HttpMethod::Get);
    assert_eq!(request.path, "/api/organizations/org-a/plugin-policy");
    assert_eq!(request.bearer.as_deref(), Some("fixture-access"));
    assert!(request.body.is_none());
}

#[test]
fn explicit_denial_withdraws_the_policy_without_echoing_any_response_body() {
    for status in [401, 403, 404, 410, 302, 503] {
        let (secrets, _) = test_secrets();
        let transport = FakeTransport::new(vec![response(status, json!({"error":"fixture text"}))]);
        let client = CloudClient::new(&transport, &secrets, "work", DEFAULT_API_BASE);
        client
            .save_auth(auth("fixture-access", "fixture-refresh", "member"))
            .unwrap();
        let withdrawn = Cell::new(false);
        let error = deliver(
            &client,
            "org-a",
            "member",
            |_| panic!(),
            || {
                withdrawn.set(true);
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(withdrawn.get(), matches!(status, 401 | 403 | 404 | 410));
        assert!(!error.to_string().contains("fixture"));
        assert_eq!(transport.requests().len(), 1);
    }
}

#[test]
fn a_large_body_or_an_account_switch_cannot_install_a_policy() {
    let (secrets, _) = test_secrets();
    let transport = FakeTransport::new(vec![CloudResponse {
        status: 200,
        body: vec![0; 256 * 1024 + 1],
        retry_after: None,
    }]);
    let client = CloudClient::new(&transport, &secrets, "work", DEFAULT_API_BASE);
    client
        .save_auth(auth("fixture-access", "fixture-refresh", "member"))
        .unwrap();
    assert!(deliver(&client, "org-a", "member", |_| panic!(), || panic!()).is_err());

    struct Changed(AccountSessionStore);
    impl CloudTransport for Changed {
        fn execute(&self, _: CloudRequest) -> Result<CloudResponse> {
            self.0.save(auth("new-access", "new-refresh", "another"))?;
            Ok(response(200, json!({"fixture":true})))
        }
    }
    let changed = Changed(client.account_store.clone());
    let client = CloudClient::new(&changed, &secrets, "work", DEFAULT_API_BASE);
    let result = deliver(&client, "org-a", "member", |_| panic!(), || panic!());
    assert!(result.unwrap_err().to_string().contains("session changed"));
}
