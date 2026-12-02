use analyzer_source::{
    Account, AttachmentRef, ChatSource, Conversation, Member, MessagePage, Position, Query, Scope,
    SourceError, SourceStatus,
};
use analyzer_storage::{ChatCatalog, StorageError, Store};
use std::sync::Arc;

pub(super) struct Library {
    store: Arc<Store>,
    catalog: ChatCatalog,
}

impl Library {
    pub(super) fn new(store: Arc<Store>) -> Result<Self, StorageError> {
        let catalog = store.chat_catalog()?;
        Ok(Self { store, catalog })
    }
}

#[async_trait::async_trait]
impl ChatSource for Library {
    fn detect(&self) -> SourceStatus {
        self.catalog.status.clone()
    }
    fn accounts(&self) -> &[Account] {
        &self.catalog.accounts
    }
    fn conversations(&self) -> &[Conversation] {
        &self.catalog.conversations
    }
    fn members(&self, scopes: &[Scope]) -> Result<Vec<Member>, SourceError> {
        self.store
            .chat_members(scopes)
            .map_err(|error| SourceError::Read(error.to_string()))
    }

    async fn query(
        &self,
        query: &Query,
        before: Option<&Position>,
        page_size: usize,
    ) -> Result<MessagePage, SourceError> {
        query.validate()?;
        self.store
            .chat_page(query, before, page_size)
            .map_err(|error| SourceError::Read(error.to_string()))
    }

    fn read_attachment(&self, attachment: &AttachmentRef) -> AttachmentRef {
        attachment.clone()
    }
}
