use super::*;
use sha2::{Digest, Sha256};

#[derive(Default, Clone)]
pub(in crate::tools) struct Page {
    scope: String,
    expected: Option<String>,
    after: Option<(u64, String)>,
    fingerprint: u128,
    remaining: usize,
}

impl Page {
    pub(in crate::tools) fn new(input: &Value, root: &Path) -> Result<Self, ToolError> {
        let mut scope = input.clone();
        let cursor = scope.as_object_mut().and_then(|m| m.remove("cursor"));
        scope.sort_all_objects();
        let scope = content_hash(format!("{root:?} {scope}").as_bytes());
        let mut page = Self {
            scope,
            ..Self::default()
        };
        if let Some(cursor) = cursor {
            let raw = cursor
                .as_str()
                .filter(|s| s.len() <= 65536)
                .ok_or_else(stale)?;
            let (expected, order, path): (String, u64, String) =
                serde_json::from_str(raw).map_err(|_| stale())?;
            page.expected = Some(expected);
            page.after = Some((order, path));
        }
        Ok(page)
    }
    pub(in crate::tools) fn resumed(&self) -> bool {
        self.after.is_some()
    }
    pub(in crate::tools) fn accept(&mut self, key: u64, path: &str, directory: bool) -> bool {
        let hash = Sha256::new()
            .chain_update(key.to_be_bytes())
            .chain_update([u8::from(directory)])
            .chain_update(path.as_bytes())
            .finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&hash[..16]);
        self.fingerprint = self.fingerprint.wrapping_add(u128::from_be_bytes(bytes));
        if self
            .after
            .as_ref()
            .is_some_and(|(order, name)| (key, path) <= (*order, name.as_str()))
        {
            return false;
        }
        self.remaining += 1;
        true
    }
    pub(in crate::tools) fn finish(
        &self,
        shown: usize,
        last: Option<(u64, &str)>,
    ) -> Result<Option<String>, ToolError> {
        let digest = |key: u64, name: &str| {
            content_hash(format!("{}:{}:{key}:{name}", self.scope, self.fingerprint).as_bytes())
        };
        if self
            .expected
            .as_ref()
            .zip(self.after.as_ref())
            .is_some_and(|(expected, (key, name))| *expected != digest(*key, name))
        {
            return Err(stale());
        }
        if self.remaining <= shown {
            return Ok(None);
        }
        let (order, path) = last.ok_or_else(stale)?;
        Ok(Some(json!([digest(order, path), order, path]).to_string()))
    }
}

fn stale() -> ToolError {
    ToolError::invalid_input(
        "Invalid or stale cursor. Restart without cursor and keep the same path, query and options between pages.",
    )
}
