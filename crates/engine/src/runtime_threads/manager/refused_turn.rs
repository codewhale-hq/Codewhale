use super::*;

impl RuntimeThreadManager {
    pub(super) async fn finish_classifier_admission<T>(
        &self,
        result: Result<T>,
        operation: Option<&PreparedRuntimeTurnOperation>,
        turn_id: &str,
    ) -> Result<T> {
        if result.as_ref().is_err_and(|error| {
            error.is::<crate::model_routing::classifier_admission::ClassifierCredentialRefused>()
        }) {
            let manager = self.clone();
            let operation = operation.cloned();
            let turn_id = turn_id.to_owned();
            codewhale_runtime::runtime_control::owner_work(move || {
                let fingerprint = operation
                    .as_ref()
                    .map(|operation| operation.binding.operation_key_fingerprint.as_str());
                manager.store.with_turn_operation_claim(fingerprint, || {
                    if let Some(operation) = &operation {
                        manager.verify_turn_preparation(operation)?;
                    }
                    manager.release_refused_preparation(operation.as_ref(), &turn_id)
                })
            })
            .await?;
        }
        result
    }

    pub(super) fn claim_parent_credential(
        &self,
        route: &crate::route_runtime::ResolvedRuntimeRoute,
        operation: Option<&PreparedRuntimeTurnOperation>,
        turn_id: &str,
        admit: impl FnOnce(),
    ) -> Result<()> {
        if let Err(reason) = route.claim_preflighted_credential(admit) {
            if let Some(operation) = operation.filter(|operation| operation.preparation.is_some()) {
                self.release_refused_preparation(Some(operation), turn_id)
                    .with_context(|| reason)?;
            }
            bail!(reason);
        }
        Ok(())
    }

    fn release_refused_preparation(
        &self,
        operation: Option<&PreparedRuntimeTurnOperation>,
        turn_id: &str,
    ) -> Result<()> {
        let _mutation = self.store.turn_mutation.lock();
        let mut turn = self.store.load_turn(turn_id)?;
        anyhow::ensure!(turn.routing_settlement, "turn was already admitted");
        let has_usage = !turn.routed_usage_source_ids.is_empty()
            || turn.routed_usage_dropped_records != 0
            || !turn.decision_receipts.is_empty();
        if has_usage && let Some(operation) = operation.filter(|op| op.requested_turn_id.is_some())
        {
            let ticket = operation
                .preparation
                .as_ref()
                .context("classifier preparation is absent")?;
            turn.id = format!("turn_unaccepted_{}", ticket.0.id);
            if turn.source_usage_origin_turn_id.as_deref() == Some(turn_id) {
                turn.source_usage_origin_turn_id = Some(turn.id.clone());
            }
            self.store.save_turn(&turn)?;
        }
        if !has_usage || turn.id != turn_id {
            self.store.remove_turn(turn_id)?;
        }
        if let Some(operation) = operation {
            remove_file_if_exists(
                &self
                    .store
                    .turn_operation_path(&operation.binding.operation_key_fingerprint)?,
            )?;
        }
        Ok(())
    }
}
