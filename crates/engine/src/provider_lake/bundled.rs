use super::SharedSnapshot;
use codewhale_config::catalog::{CatalogSnapshot, bundled_catalog_offerings};
use std::sync::{Arc, RwLock};

static BUNDLED_SNAPSHOT: RwLock<Option<(u64, Arc<SharedSnapshot>)>> = RwLock::new(None);

pub(super) fn bundled_snapshot() -> Arc<SharedSnapshot> {
    let generation = codewhale_config::cloud_facts::overlay::snapshot().generation;
    if let Ok(cache) = BUNDLED_SNAPSHOT.read()
        && let Some((current, snapshot)) = cache.as_ref()
        && *current == generation
    {
        return Arc::clone(snapshot);
    }
    let snapshot = Arc::new(SharedSnapshot::from_owned(CatalogSnapshot {
        offerings: bundled_catalog_offerings(),
    }));
    if let Ok(mut cache) = BUNDLED_SNAPSHOT.write()
        && cache
            .as_ref()
            .is_none_or(|(current, _)| *current < generation)
    {
        *cache = Some((generation, Arc::clone(&snapshot)));
    }
    snapshot
}
