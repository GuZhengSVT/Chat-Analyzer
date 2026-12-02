use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, sync::Mutex};
use thiserror::Error;

mod chats;
pub use chats::ChatCatalog;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("无法访问 Chat Analyzer SQLite 存储")]
    Database(#[from] rusqlite::Error),
    #[error("Chat Analyzer 本地记录格式有误")]
    Json(#[from] serde_json::Error),
    #[error("Chat Analyzer 本地存储暂不可用")]
    Lock,
    #[error("导入已取消")]
    Cancelled,
}

#[derive(Clone, Copy)]
pub enum Collection {
    Profiles,
    Templates,
    History,
    Checkpoints,
    Settings,
}

impl Collection {
    fn table(self) -> &'static str {
        match self {
            Self::Profiles => "providers",
            Self::Templates => "prompt_templates",
            Self::History => "analysis_results",
            Self::Checkpoints => "sync_checkpoints",
            Self::Settings => "app_settings",
        }
    }
}

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let connection = Connection::open(path)?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        connection.execute_batch("
            PRAGMA foreign_keys = ON;
            PRAGMA secure_delete = ON;
            CREATE TABLE IF NOT EXISTS providers (id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS prompt_templates (id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS analysis_results (id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS sync_checkpoints (id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS app_settings (id TEXT PRIMARY KEY, payload TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS analysis_chunks (
                fingerprint TEXT NOT NULL, chunk INTEGER NOT NULL, payload TEXT NOT NULL,
                updated INTEGER NOT NULL, PRIMARY KEY (fingerprint, chunk)
            );
            DELETE FROM analysis_chunks WHERE updated < unixepoch() - 2592000;
        ")?;
        connection.execute_batch(chats::SCHEMA)?;
        Ok(Self(Mutex::new(connection)))
    }

    pub fn put(
        &self,
        collection: Collection,
        id: &str,
        value: &impl Serialize,
    ) -> Result<(), StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        write(&db, collection, id, value)?;
        Ok(())
    }

    pub fn get<T: DeserializeOwned>(
        &self,
        collection: Collection,
        id: &str,
    ) -> Result<Option<T>, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let query = format!("SELECT payload FROM {} WHERE id=?1", collection.table());
        let value = db
            .query_row(&query, [id], |row| row.get::<_, String>(0))
            .optional()?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    pub fn list<T: DeserializeOwned>(
        &self,
        collection: Collection,
    ) -> Result<Vec<T>, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let query = format!(
            "SELECT payload FROM {} ORDER BY rowid DESC",
            collection.table()
        );
        let mut statement = db.prepare(&query)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub fn delete(&self, collection: Collection, id: &str) -> Result<(), StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let query = format!("DELETE FROM {} WHERE id=?1", collection.table());
        db.execute(&query, [id])?;
        Ok(())
    }

    pub fn chunk<T: DeserializeOwned>(
        &self,
        fingerprint: &str,
        index: usize,
    ) -> Result<Option<T>, StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let value = db
            .query_row(
                "SELECT payload FROM analysis_chunks WHERE fingerprint=?1 AND chunk=?2",
                params![fingerprint, index as i64],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        value
            .map(|value| serde_json::from_str(&value).map_err(Into::into))
            .transpose()
    }

    pub fn put_chunk(
        &self,
        fingerprint: &str,
        index: usize,
        value: &impl Serialize,
    ) -> Result<(), StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        db.execute(
            "INSERT OR REPLACE INTO analysis_chunks VALUES(?1, ?2, ?3, unixepoch())",
            params![fingerprint, index as i64, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn clear_chunks(&self) -> Result<(), StorageError> {
        let db = self.0.lock().map_err(|_| StorageError::Lock)?;
        db.execute("DELETE FROM analysis_chunks", [])?;
        Ok(())
    }

    pub fn clear_reports(&self) -> Result<u64, StorageError> {
        let mut db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = transaction.execute("DELETE FROM analysis_results", [])?;
        transaction.execute_batch("DELETE FROM sync_checkpoints; DELETE FROM analysis_chunks;")?;
        transaction.commit()?;
        Ok(removed as u64)
    }

    pub fn finish(
        &self,
        fingerprint: &str,
        report_id: &str,
        report: &impl Serialize,
        checkpoint_id: &str,
        checkpoint: &impl Serialize,
    ) -> Result<(), StorageError> {
        let mut db = self.0.lock().map_err(|_| StorageError::Lock)?;
        let transaction = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        write(&transaction, Collection::History, report_id, report)?;
        write(
            &transaction,
            Collection::Checkpoints,
            checkpoint_id,
            checkpoint,
        )?;
        transaction.execute(
            "DELETE FROM analysis_chunks WHERE fingerprint=?1",
            [fingerprint],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

fn write(
    db: &Connection,
    collection: Collection,
    id: &str,
    value: &impl Serialize,
) -> Result<(), StorageError> {
    let query = format!(
        "INSERT INTO {} (id, payload) VALUES(?1, ?2) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
        collection.table()
    );
    db.execute(&query, params![id, serde_json::to_string(value)?])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_and_finishes_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.sqlite3");
        let store = Store::open(&path).unwrap();
        store.put_chunk("request", 0, &"partial").unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.chunk::<String>("request", 0).unwrap().as_deref(),
            Some("partial")
        );
        store
            .finish("request", "report", &"complete", "scope", &42)
            .unwrap();
        assert_eq!(
            store.list::<String>(Collection::History).unwrap(),
            ["complete"]
        );
        assert_eq!(
            store.get::<u32>(Collection::Checkpoints, "scope").unwrap(),
            Some(42)
        );
        assert!(store.chunk::<String>("request", 0).unwrap().is_none());
        store.delete(Collection::History, "report").unwrap();
        assert!(
            store
                .list::<String>(Collection::History)
                .unwrap()
                .is_empty()
        );
    }
}
