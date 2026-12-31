use std::collections::BTreeMap;

use serde_json::Value;

use super::{MAX_CONCURRENT_CALLS, ToolResultContentBlock};

const FIELD: &str = "image_ref";

#[derive(Default)]
pub(super) struct ProgramImages {
    scope: Option<String>,
    calls: BTreeMap<usize, (String, Vec<ToolResultContentBlock>)>,
}

impl ProgramImages {
    pub(super) fn remember(
        &mut self,
        seq: usize,
        payload: &mut Value,
        blocks: Vec<ToolResultContentBlock>,
        mcp: bool,
    ) {
        let scope = self
            .scope
            .get_or_insert_with(|| format!("cw-image:{}:", uuid::Uuid::new_v4()));
        let token = format!("{scope}{}", uuid::Uuid::new_v4());
        let reference = Value::String(token.clone());
        payload[FIELD] = reference.clone();
        if mcp
            && let Some(items) = payload
                .pointer_mut("/content/content")
                .and_then(Value::as_array_mut)
        {
            let mut images = items.iter_mut().filter(|item| item["type"] == "image");
            if let Some(image) = images.next()
                && images.next().is_none()
                && image.get(FIELD).is_none()
            {
                image[FIELD] = reference;
            }
        }
        self.calls.insert(seq, (token, blocks));
        while self.calls.len() > MAX_CONCURRENT_CALLS {
            self.calls.pop_first();
        }
    }

    pub(super) fn take_returned(
        &mut self,
        value: &mut Value,
    ) -> Result<Vec<ToolResultContentBlock>, &'static str> {
        let Some(scope) = self.scope.take() else {
            return Ok(Vec::new());
        };
        let mut requested: Option<String> = None;
        let mut ambiguous = false;
        visit_refs(value, &scope, &mut |token| {
            if let Some(prior) = &requested {
                ambiguous |= prior != token;
            } else {
                requested = Some(token.to_owned());
            }
        });
        let calls = std::mem::take(&mut self.calls);
        if ambiguous {
            return Err(
                "Multiple images returned. Return one tool result per step to select its image.",
            );
        }
        match requested {
            None => Ok(Vec::new()),
            Some(id) => calls.into_values().find_map(|(token, blocks)| (token == id).then_some(blocks)).ok_or("Image expired during this program. Request a fresh capture and return that result."),
        }
    }
}

fn visit_refs(value: &mut Value, prefix: &str, visit: &mut impl FnMut(&str)) {
    match value {
        Value::Object(map) => {
            if let Some(token) = map
                .get(FIELD)
                .and_then(Value::as_str)
                .filter(|s| s.starts_with(prefix))
            {
                visit(token);
                map.remove(FIELD);
            }
            for child in map.values_mut() {
                visit_refs(child, prefix, visit);
            }
        }
        Value::Array(items) => {
            for child in items {
                visit_refs(child, prefix, visit);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(images: &mut ProgramImages, seq: usize) -> Value {
        let mut result = json!({"content":{"content":[{"type":"image","data":"placeholder"}]}});
        images.remember(
            seq,
            &mut result,
            vec![ToolResultContentBlock::Image {
                mime_type: "image/png".into(),
                data: seq.to_string(),
            }],
            true,
        );
        result
    }

    #[test]
    fn identical_receipts_use_only_the_returned_reference_in_either_completion_order() {
        for order in [[1, 2], [2, 1]] {
            let mut images = ProgramImages::default();
            let results = order.map(|n| record(&mut images, n));
            assert_ne!(results[0][FIELD], results[1][FIELD]);
            let mut chosen = json!({"nested":[results[0],results[0]["content"]]});
            let blocks = images.take_returned(&mut chosen).unwrap();
            assert!(
                matches!(&blocks[..],[ToolResultContentBlock::Image{data,..}] if data==&order[0].to_string())
            );
            assert!(!chosen.to_string().contains(FIELD));
        }
    }

    #[test]
    fn identical_text_alone_forgery_and_ambiguous_results_do_not_attach_pixels() {
        let mut images = ProgramImages::default();
        let _ = record(&mut images, 1);
        let mut unrelated = json!({"content":{"content":[{"type":"image","data":"placeholder"}]}});
        assert!(images.take_returned(&mut unrelated).unwrap().is_empty());
        let mut a = record(&mut images, 1);
        let b = record(&mut images, 2);
        assert!(
            images
                .take_returned(&mut json!([a, b]))
                .unwrap_err()
                .contains("Multiple")
        );
        let c = record(&mut images, 3);
        assert!(images.take_returned(&mut a).unwrap().is_empty());
        let mut fake = record(&mut images, 4);
        fake["content"] = c;
        fake[FIELD] = json!(format!("{}fake", fake[FIELD].as_str().unwrap()));
        assert!(images.take_returned(&mut fake).is_err());
    }

    #[test]
    fn eviction_follows_call_order_and_reports_expiry() {
        let mut images = ProgramImages::default();
        for seq in (2..=MAX_CONCURRENT_CALLS + 1).rev() {
            let _ = record(&mut images, seq);
        }
        let mut first = record(&mut images, 1);
        assert_eq!(images.calls.len(), MAX_CONCURRENT_CALLS);
        assert!(
            images
                .take_returned(&mut first)
                .unwrap_err()
                .contains("expired")
        );
    }
}
