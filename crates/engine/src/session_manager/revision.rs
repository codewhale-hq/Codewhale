use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionVersion {
    pub revision: Option<u64>,
    pub content_sha256: String,
}

pub(super) fn next_revision(known: Option<u64>) -> u64 {
    next_revision_at(
        known,
        u64::try_from(Utc::now().timestamp_millis()).unwrap_or(0),
    )
}

fn next_revision_at(known: Option<u64>, now_ms: u64) -> u64 {
    known.map_or(now_ms, |known| now_ms.max(known.saturating_add(1)))
}

pub(crate) fn advance_document_revision(document: &mut serde_json::Value) {
    let Some(metadata) = document
        .get_mut("metadata")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    if !metadata.contains_key("publication_id") && !metadata.contains_key("revision") {
        return;
    }
    let known = metadata.get("revision").and_then(serde_json::Value::as_u64);
    metadata.insert("revision".to_string(), next_revision(known).into());
}

impl SessionManager {
    pub fn session_version(&self, id: &str) -> io::Result<Option<SessionVersion>> {
        let path = self.validated_session_path(id)?;
        self.with_session_observation(id, || {
            let Some(content_sha256) = Self::hash_session_record(&path)? else {
                return Ok(None);
            };
            Ok(Some(SessionVersion {
                revision: Self::load_session_metadata(&path)?.revision,
                content_sha256,
            }))
        })
        .map(Option::flatten)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_rise_even_when_the_clock_goes_back_or_an_older_build_drops_them() {
        assert_eq!(next_revision_at(None, 1_000), 1_000);
        assert_eq!(next_revision_at(Some(1_000), 1_000), 1_001);
        assert_eq!(next_revision_at(Some(1_001), 400), 1_002);
        assert_eq!(next_revision_at(None, 2_000), 2_000);
    }
}
