use super::*;
use crate::runtime_threads::manager::{ApprovalOwnerRequired, ApprovalResponder};

#[tokio::test]
async fn a_linked_device_answers_an_owner_only_request_once_and_never_for_later() -> Result<()> {
    let manager = test_manager(test_runtime_dir())?;
    let thread = manager
        .create_thread(CreateThreadRequest::default())
        .await?;
    for (once, saved) in [
        (
            ExternalApprovalDecision::Allow { remember: false },
            ExternalApprovalDecision::Allow { remember: true },
        ),
        (
            ExternalApprovalDecision::Deny { remember: false },
            ExternalApprovalDecision::Deny { remember: true },
        ),
    ] {
        let (id, mut answer) =
            manager.register_owner_only_pending_approval_for_thread_for_test(&thread.id, "call");
        for (decision, responder) in [
            (once, None),
            (once, Some(ApprovalResponder::Phone)),
            (once, Some(ApprovalResponder::Desktop)),
            (saved, Some(ApprovalResponder::LinkedDevice)),
        ] {
            let error = manager
                .deliver_approval_from(&id, None, decision, responder)
                .await
                .expect_err("only a one-time linked answer is accepted");
            assert!(
                error.is::<ApprovalOwnerRequired>(),
                "{responder:?}: {error:#}"
            );
            assert!(answer.try_recv().is_err());
        }
        assert!(
            manager
                .deliver_approval_from(&id, None, once, Some(ApprovalResponder::LinkedDevice))
                .await?
        );
        assert_eq!(answer.try_recv()?, once);
        assert!(
            !manager
                .deliver_approval_from(&id, None, once, Some(ApprovalResponder::LinkedDevice))
                .await?
        );
    }
    assert!(
        manager
            .deliver_approval_with_standing_rule("any", Some(ApprovalResponder::LinkedDevice))
            .await
            .is_err_and(|error| error.is::<ApprovalOwnerRequired>())
    );
    Ok(())
}

#[test]
fn a_client_cannot_declare_itself_the_linked_device() {
    assert_eq!(
        serde_json::to_value(ApprovalResponder::LinkedDevice).unwrap(),
        "linked_device"
    );
    assert!(
        serde_json::from_value::<ApprovalResponder>(serde_json::json!("linked_device")).is_err()
    );
}
