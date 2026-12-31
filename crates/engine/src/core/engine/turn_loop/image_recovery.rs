use super::*;
use crate::tools::codemode::NestedCallVerdict;
use crate::tools::user_input::UserInputAnswerKind;
use crate::tools::web::consent::{ThirdPartySearch, ThirdPartySearchPermit};
use codewhale_runtime::config::SearchProvider;
use serde_json::{Value, json};

const SKIP: &str = "Skip";
const PAGES: &str = "Use web pages instead";
const RETRY: &str = "Retry failed queries";
const DEEP: &str = "DeepSeek images once (paid)";
const DDG: &str = "DuckDuckGo Images once";

struct Batch {
    provider: &'static str,
    indices: Vec<usize>,
    queries: Vec<Value>,
    delay: Option<u64>,
    http_status: Option<u64>,
}

impl Batch {
    fn read(input: &Value, output: &Value) -> Option<Self> {
        let original = input["image_query"].as_array()?;
        let rows = output["image_query"].as_array()?;
        let recovery = &output["image_recovery"];
        let provider = match recovery["provider"].as_str()? {
            "duckduckgo_images" => "duckduckgo_images",
            "deepseek_search" => "deepseek_search",
            _ => return None,
        };
        if rows.len() != original.len() {
            return None;
        }
        let mut indices = Vec::new();
        let mut queries = Vec::new();
        for (index, (row, query)) in rows.iter().zip(original).enumerate() {
            if row["source"] != provider || row["query"].as_str()? != query["q"].as_str()?.trim() {
                return None;
            }
            match row["status"].as_str()? {
                "completed" => continue,
                "failed" | "unsent" => {
                    indices.push(index);
                    queries.push(query.clone());
                }
                _ => return None,
            }
        }
        if indices.is_empty() || recovery["outstanding_indices"] != json!(indices) {
            return None;
        }
        let failure = &recovery["failure"];
        let delay = (failure["retryable"] == true
            && matches!(failure["http_status"].as_u64(), Some(408 | 429 | 500..=599)))
        .then(|| failure["retry_after_seconds"].as_u64().unwrap_or(1));
        Some(Self {
            provider,
            indices,
            queries,
            delay,
            http_status: failure["http_status"].as_u64(),
        })
    }

    fn question(&self, managed: bool, limit: usize) -> Value {
        let mut options =
            vec![json!({"label":SKIP,"description":"Keep completed results. Send nothing else."})];
        if let Some(wait) = self.delay {
            options.push(json!({"label":RETRY,"description":format!("Use the same provider after {wait}s. Provider fees may apply.")}));
        }
        if !managed {
            if self.provider == "deepseek_search" {
                options.push(json!({"label":DDG,"description":"Send only outstanding queries to DuckDuckGo. Keep the saved route."}));
            } else if self.queries.iter().all(|q| q.get("locale").is_none()) {
                options.push(json!({"label":DEEP,"description":"Send outstanding queries to the paid DeepSeek Search API. Requires a search key. Keep the saved route."}));
            }
        }
        if self
            .queries
            .first()
            .is_some_and(|q| q.get("locale").is_none())
        {
            options.push(json!({"label":PAGES,"description":"Search pages for the first outstanding query only. Keep the others unsent. Provider fees may apply."}));
        }
        options.truncate(limit);
        let provider = if self.provider == "deepseek_search" {
            "DeepSeek Search API (paid)"
        } else {
            "DuckDuckGo Images"
        };
        let status = self
            .http_status
            .map(|n| format!(" (HTTP {n})"))
            .unwrap_or_default();
        json!({"questions":[{"header":"Images","id":"image_recovery","question":format!("{provider} did not finish{status}. What should happen to the {} outstanding queries?",self.queries.len()),"options":options}]})
    }

    fn input(&self, choice: &str, original: &Value) -> Value {
        let mut next = if choice == PAGES {
            json!({"search_query":[self.queries[0]]})
        } else {
            json!({"image_query":self.queries})
        };
        if let Some(length) = original.get("response_length") {
            next["response_length"] = length.clone();
        }
        next
    }
}

fn merge(output: &mut Value, next: &Value, batch: &Batch, choice: &str) -> Option<bool> {
    if choice == PAGES {
        let pages = next["search_query"].as_array()?;
        if pages.len() != 1
            || pages[0]["query"].as_str()
                != batch.queries.first()?.get("q")?.as_str().map(str::trim)
        {
            return None;
        }
        let mut combined = output["search_query"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        combined.extend_from_slice(pages);
        output["search_query"] = Value::Array(combined);
        output["image_recovery"]["action"] = json!(
            "The person chose pages for the first outstanding query only. Do not repeat searches."
        );
        return Some(false);
    }
    let replacements = next["image_query"].as_array()?;
    if replacements.len() != batch.indices.len() {
        return None;
    }
    let mut remaining = Vec::new();
    for (idx, replacement) in batch.indices.iter().zip(replacements) {
        if replacement["query"] != output["image_query"][*idx]["query"] {
            return None;
        }
        if replacement["status"] != "completed" {
            remaining.push(*idx);
        }
        output["image_query"][*idx] = replacement.clone();
    }
    if remaining.is_empty() {
        output.as_object_mut()?.remove("image_recovery");
        Some(true)
    } else {
        let mut recovery = next.get("image_recovery")?.clone();
        recovery["outstanding_indices"] = json!(remaining);
        recovery["action"] =
            json!("The one-time attempt did not complete. Do not retry automatically.");
        output["image_recovery"] = recovery;
        Some(false)
    }
}

fn record_stop(result: &mut ToolResult, output: &mut Value, reason: &str) {
    output["image_recovery"]["action"] = json!(reason);
    output["image_recovery"]["failure"]["retryable"] = json!(false);
    result.metadata.get_or_insert_with(|| json!({}))["image_search_failure"] =
        output["image_recovery"].clone();
    result.content = output.to_string();
}

impl Engine {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn offer_image_recovery(
        &mut self,
        id: &str,
        input: &Value,
        result: &mut ToolResult,
        env: &mut NestedGateEnv<'_>,
        catalog: &mut Vec<codewhale_models::Tool>,
        active: &mut std::collections::HashSet<String>,
        registry: Option<&crate::tools::ToolRegistry>,
        mode: AppMode,
        lock: Arc<RwLock<()>>,
    ) {
        if !self.search_consent_can_prompt()
            || !self.config.user_input_responder
            || self.has_pending_turn_steer()
            || self.cancel_token.is_cancelled()
            || env.authority_changed
        {
            return;
        }
        let Ok(mut output) = serde_json::from_str::<Value>(&result.content) else {
            return;
        };
        let Some(batch) = Batch::read(input, &output) else {
            return;
        };
        let limits = self.config.user_input_limits;
        let payload = batch.question(
            self.api_config.search_layer_outranks_document,
            limits.max_options,
        );
        let Ok(mut request) = UserInputRequest::from_value_with_limits(&payload, limits) else {
            return;
        };
        request.require_typed_answers = true;
        let mut initial = output["image_recovery"].clone();
        if let Some(object) = initial.as_object_mut() {
            object.remove("action");
        }
        record_stop(
            result,
            &mut output,
            "No confirmed recovery. Keep completed results and do not retry.",
        );
        let prompt = format!("{id}.image-choice");
        let Ok(response) = self
            .await_user_input_withdrawal(&prompt, request, CancellationToken::new(), None, None)
            .await
        else {
            return;
        };
        let [answer] = response.answers.as_slice() else {
            return;
        };
        let choice = answer.value.as_str();
        if answer.kind != Some(UserInputAnswerKind::Choice) || choice == SKIP {
            record_stop(
                result,
                &mut output,
                "The person skipped recovery. Keep completed results and do not retry.",
            );
            return;
        }
        if !payload["questions"][0]["options"]
            .as_array()
            .is_some_and(|opts| opts.iter().any(|o| o["label"] == choice))
        {
            return;
        }
        if choice == RETRY {
            let Some(wait) = batch.delay.map(Duration::from_secs) else {
                return;
            };
            if wait >= self.nested_program_deadline() {
                return;
            }
            let cancel = self.cancel_token.clone();
            tokio::select! {
                _=cancel.cancelled()=>return,
                _=self.wait_for_pending_turn_steer()=>return,
                _=tokio::time::sleep(wait)=>{}
            }
        }
        if self.cancel_token.is_cancelled() || self.has_pending_turn_steer() {
            return;
        }
        let next = batch.input(choice, input);
        let verdict = self
            .gate_nested_call(
                env,
                id,
                1,
                "web.run".into(),
                next.clone(),
                catalog,
                active,
                registry,
                mode,
                None,
                None,
                false,
                false,
                Some((&next, choice)),
            )
            .await;
        let NestedCallVerdict::Run {
            name,
            input,
            supports_parallel,
            hook_context,
            ..
        } = verdict
        else {
            return;
        };
        if self.cancel_token.is_cancelled()
            || self.has_pending_turn_steer()
            || env.authority_changed
        {
            return;
        }
        let child_id = format!("{id}.1");
        let Some(mut context) = tool_context_for_call(self.live_tool_context(registry), &child_id)
        else {
            return;
        };
        if context.third_party_search.get() == ThirdPartySearch::Declined {
            return;
        }
        context.network_policy = self.current_network_decider();
        context.cancel_token = Some(self.cancel_token.child_token());
        if choice != PAGES {
            if self
                .api_config
                .live_image_search_provider()
                .as_deref()
                .unwrap_or("duckduckgo_images")
                != batch.provider
            {
                return;
            }
            let provider = match choice {
                DEEP => "deepseek_search",
                DDG => "duckduckgo_images",
                RETRY => batch.provider,
                _ => return,
            };
            if provider != batch.provider && self.api_config.search_layer_outranks_document {
                return;
            }
            context.image_search_path = None;
            context.image_search_provider = Some(provider.into());
            let permit = ThirdPartySearchPermit::new(context.third_party_search.get());
            permit.update_session(|session| {
                session.can_ask = true;
                session.approved_images = Some(if provider == "deepseek_search" {
                    SearchProvider::DeepSeek
                } else {
                    SearchProvider::DuckDuckGo
                });
            });
            context.third_party_search = permit;
        }
        let response = Self::execute_tool_with_lock(
            lock,
            supports_parallel,
            false,
            self.tx_event.clone(),
            context.cancel_token.clone(),
            name,
            Some(child_id),
            input,
            self.session.workspace.clone(),
            registry,
            None,
            Some(context.clone()),
        );
        let cancel = self.cancel_token.clone();
        let timeout = self.nested_program_deadline();
        let Ok(rich) = (tokio::select! {
            biased;
            _=cancel.cancelled()=>return,
            _=self.wait_for_pending_turn_steer()=>return,
            outcome=tokio::time::timeout(timeout,response)=>match outcome{Ok(result)=>result,Err(_)=>return}
        }) else {
            return;
        };
        let Ok(replacement) = serde_json::from_str::<Value>(&rich.result.content) else {
            if let Some(meta) = rich
                .result
                .metadata
                .filter(|m| m["evidence_available"] == true)
            {
                output["image_recovery_attempt"] =
                    json!({"choice":choice,"artifact":meta["artifact_relative_path"]});
                result.metadata = Some(meta);
                record_stop(
                    result,
                    &mut output,
                    "Recovery saved separately. Retrieve the evidence. Do not repeat requests.",
                );
            }
            return;
        };
        let Some(success) = merge(&mut output, &replacement, &batch, choice) else {
            return;
        };
        output["image_recovery_attempt"] = json!({"choice":choice,"original":initial,"hook_context":hook_context,"full_result_artifact":replacement.get("full_result_artifact")});
        if let Some(recovery) = output.get_mut("image_recovery").filter(|v| v.is_object()) {
            recovery["failure"]["retryable"] = json!(false);
        }
        let Ok(mut merged) = crate::tools::web_run::bounded_web_run_result(&output, &context)
        else {
            return;
        };
        merged.success = success && rich.result.success;
        if merged.metadata.is_none() {
            merged.metadata = rich.result.metadata.or_else(|| result.metadata.take());
            if let Some(object) = merged.metadata.as_mut().and_then(Value::as_object_mut) {
                object.remove("image_search_failure");
            }
        }
        if let Some(recovery) = output.get("image_recovery") {
            merged.metadata.get_or_insert_with(|| json!({}))["image_search_failure"] =
                recovery.clone();
        }
        *result = merged;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(status: u16) -> (Value, Value) {
        let input = json!({
            "open":[{"ref_id":"old_page"}],
            "image_query":[{"q":"done"},{"q":"failed","domains":["shop.example"]},{"q":"unsent"}],
            "response_length":"short"
        });
        let output = json!({
            "open":[{"title":"kept"}],
            "image_query":[
                {"query":"done","source":"duckduckgo_images","status":"completed","results":[{"ref_id":"img_1"}]},
                {"query":"failed","source":"duckduckgo_images","status":"failed"},
                {"query":"unsent","source":"duckduckgo_images","status":"unsent"}
            ],
            "image_recovery":{"provider":"duckduckgo_images","outstanding_indices":[1,2],"failure":{"http_status":status,"retry_after_seconds":5,"retryable":true}}
        });
        (input, output)
    }

    #[test]
    fn skip_stops_retry_in_metadata_and_content() {
        let (_, mut output) = fixture(429);
        let mut result = ToolResult::error("failed");
        record_stop(&mut result, &mut output, "Skipped");
        let body: Value = serde_json::from_str(&result.content).unwrap();
        assert_eq!(body["image_recovery"]["failure"]["retryable"], false);
        assert_eq!(
            body["image_recovery"],
            result.metadata.unwrap()["image_search_failure"]
        );
    }

    #[test]
    fn unchanged_403_cannot_be_retried_or_resent_as_completed_work() {
        let (input, mut output) = fixture(403);
        let batch = Batch::read(&input, &output).unwrap();
        let question = batch.question(false, 4);
        let request = UserInputRequest::from_value(&question).unwrap();
        assert!(request.questions[0].question.contains("403"));
        let labels = request.questions[0]
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(labels, [SKIP, DEEP, PAGES]);
        assert!(!batch.question(true, 4).to_string().contains(DEEP));
        let next = batch.input(DEEP, &input);
        assert_eq!(
            next,
            json!({"image_query":[{"q":"failed","domains":["shop.example"]},{"q":"unsent"}],"response_length":"short"})
        );
        let response = json!({"image_query":[
            {"query":"failed","source":"deepseek_search","status":"completed"},
            {"query":"unsent","source":"deepseek_search","status":"completed"}
        ]});
        assert_eq!(merge(&mut output, &response, &batch, DEEP), Some(true));
        assert_eq!(output["image_query"][0]["results"][0]["ref_id"], "img_1");
        assert_eq!(output["image_query"][1]["source"], "deepseek_search");
        assert_eq!(output["open"][0]["title"], "kept");
        assert!(output.get("image_recovery").is_none());
    }

    #[test]
    fn retry_respects_retry_after_and_remaps_failures_to_original_positions() {
        let (input, mut output) = fixture(429);
        let batch = Batch::read(&input, &output).unwrap();
        assert_eq!(batch.delay, Some(5));
        assert!(batch.question(false, 4).to_string().contains(RETRY));
        let response = json!({"image_query":[
            {"query":"failed","status":"completed"},
            {"query":"unsent","status":"failed"}
        ],"image_recovery":{"outstanding_indices":[1]}});
        assert_eq!(merge(&mut output, &response, &batch, RETRY), Some(false));
        assert_eq!(output["image_recovery"]["outstanding_indices"], json!([2]));
    }

    #[test]
    fn pages_do_not_clear_image_failure_or_replay_other_operations() {
        let (input, mut output) = fixture(403);
        let batch = Batch::read(&input, &output).unwrap();
        let next = batch.input(PAGES, &input);
        assert_eq!(next["search_query"][0]["domains"], json!(["shop.example"]));
        assert_eq!(next["search_query"].as_array().unwrap().len(), 1);
        assert!(next.get("image_query").is_none() && next.get("open").is_none());
        let response = json!({"search_query":[{"query":"failed"}]});
        assert_eq!(merge(&mut output, &response, &batch, PAGES), Some(false));
        assert_eq!(output["image_query"][1]["status"], "failed");
        assert_eq!(output["search_query"], response["search_query"]);
        output["image_recovery"]["outstanding_indices"] = json!([0, 1, 2]);
        assert!(Batch::read(&input, &output).is_none());
    }
}
