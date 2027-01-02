use super::*;

impl TaskManager {
    pub fn session_store_binding(&self) -> Option<crate::runtime_threads::RuntimeStoreBinding> {
        self.runtime_threads
            .as_ref()
            .map(|runtime| runtime.session_store_binding())
    }
}
