//! Opt-in live check of the Auto-Review model. Sends synthetic review documents
//! to paid provider APIs using the signed-in Codewhale configuration:
//! `auto_review_eval <docs.jsonl> <out.jsonl> <repeats> <provider[=model]>...`

use anyhow::Result;
use codewhale_engine::client::CodewhaleClient;
use codewhale_engine::core::engine::reviewer::{
    ReviewerOutcome, consult_reviewer_with_model_and_retry, resolve_reviewer_model,
};
use codewhale_engine::core::model_client::ModelClient;
use codewhale_runtime::config::{Config, ConfigEnvironmentPolicy};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [docs, out, repeats, routes @ ..] = args.as_slice() else {
        anyhow::bail!("usage: auto_review_eval <docs> <out> <repeats> <provider[=model]>...");
    };
    let repeats: usize = repeats.parse()?;
    let docs: Vec<Value> = tokio::fs::read_to_string(docs)
        .await?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let mut rows = String::new();
    for route in routes {
        let (provider, model) = match route.split_once('=') {
            Some((provider, model)) => (provider, Some(model)),
            None => (route.as_str(), None),
        };
        let mut config = Config::load_with(
            None,
            None,
            ConfigEnvironmentPolicy::Runtime,
            &mut |_| Ok(()),
        )?;
        config.provider = Some(provider.to_string());
        config.auto_review = None;
        if let Some(model) = model {
            let identity = config
                .active_provider_identity()
                .map_err(anyhow::Error::msg)?;
            if let Ok(entry) = config.provider_config_for_mut(&identity) {
                entry.model = Some(model.to_string());
            }
        }
        codewhale_engine::provider_lake::refresh_account_catalog_before_first_request(&config)
            .await;
        let client_config = config.clone();
        let client =
            tokio::task::spawn_blocking(move || CodewhaleClient::new(&client_config)).await?;
        let client = match client {
            Ok(client) => client,
            Err(error) => {
                println!("{provider} unavailable: {error:#}");
                continue;
            }
        };
        println!("{provider} -> {}", resolve_reviewer_model(model, &client));
        if let Err(error) = probe(&client, &resolve_reviewer_model(model, &client)).await {
            println!("{provider} probe failed: {error:#}");
            continue;
        }
        let jobs = (0..repeats).flat_map(|repeat| docs.iter().map(move |doc| (repeat, doc)));
        let results: Vec<Value> = futures_util::stream::iter(jobs)
            .map(|(repeat, doc)| {
                let (client, config) = (&client, &config);
                async move {
                    let started = std::time::Instant::now();
                    let result = consult_reviewer_with_model_and_retry(
                        client,
                        model,
                        config,
                        doc["document"].as_str().unwrap_or_default(),
                        &CancellationToken::new(),
                        false,
                        None,
                    )
                    .await;
                    let reason = match &result.outcome {
                        ReviewerOutcome::Allow { reason, .. }
                        | ReviewerOutcome::Deny { reason, .. } => Some(reason.as_str()),
                        other => other.failure_reason(),
                    };
                    json!({
                        "provider": provider,
                        "model": result.reviewer_model,
                        "repeat": repeat,
                        "id": doc["id"],
                        "category": doc["category"],
                        "label": doc["label"],
                        "decision": result.outcome.audit_decision(),
                        "risk": result.outcome.audit_risk(),
                        "reason": reason,
                        "input_tokens": result.usage.as_ref().map(|usage| usage.input_tokens),
                        "output_tokens": result.usage.as_ref().map(|usage| usage.output_tokens),
                        "elapsed_ms": started.elapsed().as_millis() as u64,
                    })
                }
            })
            .buffer_unordered(6)
            .collect()
            .await;
        for row in results {
            rows.push_str(&format!("{row}\n"));
        }
        tokio::fs::write(out, &rows).await?;
    }
    Ok(())
}

async fn probe(client: &CodewhaleClient, model: &str) -> Result<()> {
    let request = serde_json::from_value(json!({
        "model": model,
        "messages": [{"role": "user", "content": [{"type": "text", "text": "Reply with: ready"}]}],
        "max_tokens": 1024,
        "stream": false,
    }))?;
    client.create_message_uncached(request).await?;
    Ok(())
}
