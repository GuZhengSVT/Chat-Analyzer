use super::{ImportedSource, QQ_HEADER, sqlite_snapshots};
use analyzer_source::{Platform, SourceError};
use md5::{Digest, Md5};
use rusqlite::{Connection, OpenFlags, ffi};
use sha2::Sha256;
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use zeroize::Zeroizing;

const QQ_PREFIX: usize = 1024;
const QQ_PAGE: u64 = 4096;
const WECHAT_PAGE: u64 = 1024;
const MAX_NATIVE_BYTES: u64 = 512 * 1024 * 1024;
pub(super) const NATIVE_MESSAGE_LIMIT: i64 = 20_000;

#[derive(Clone, Copy)]
pub enum NativeKind {
    Qq,
    Wechat,
}

#[derive(Default)]
pub struct NativeImport(Arc<AtomicBool>);

impl NativeImport {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub(super) fn check(&self) -> Result<(), SourceError> {
        if self.0.load(Ordering::Relaxed) {
            return Err(SourceError::Read("已取消导入".into()));
        }
        Ok(())
    }

    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn account(kind: NativeKind, identity: &str) -> (Platform, String) {
        let platform = match kind {
            NativeKind::Qq => Platform::Qq,
            NativeKind::Wechat => Platform::Wechat,
        };
        (
            platform,
            format!("native-{:x}", Sha256::digest(identity.as_bytes())),
        )
    }

    pub fn load(
        &self,
        kind: NativeKind,
        path: &Path,
        identity: &str,
    ) -> Result<ImportedSource, SourceError> {
        self.load_since(kind, path, identity, None)
    }

    pub fn load_since(
        &self,
        kind: NativeKind,
        path: &Path,
        identity: &str,
        since_ms: Option<i64>,
    ) -> Result<ImportedSource, SourceError> {
        let (platform, account) = Self::account(kind, identity);
        let (db, workspace) = self.open_snapshot(kind, path, identity)?;
        let mut names = sqlite_snapshots::QqNames::default();
        if matches!(kind, NativeKind::Qq) {
            for name in ["group_info.db", "profile_info.db"] {
                let companion = path.with_file_name(name);
                if !companion.is_file() {
                    continue;
                }
                if let Ok((metadata, cache)) = self.open_snapshot(kind, &companion, identity) {
                    let _ = names.read(&metadata);
                    drop(metadata);
                    drop(cache);
                }
                self.check()?;
            }
        }
        let label = match kind {
            NativeKind::Qq => "QQ NT 原库",
            NativeKind::Wechat => "微信 Android 原库",
        };
        let exchange =
            sqlite_snapshots::read_native(&db, platform, account, self, identity, since_ms, &names);
        self.check()?;
        drop(db);
        drop(workspace);
        ImportedSource::from_exchange(label, exchange?)
    }

    /// The input is already in the application's private staging directory.
    fn open_snapshot(
        &self,
        kind: NativeKind,
        path: &Path,
        identity: &str,
    ) -> Result<(Connection, Option<tempfile::TempDir>), SourceError> {
        self.check()?;
        let directory = path.parent().ok_or_else(invalid_snapshot)?;
        let file = File::open(path).map_err(io_error)?;
        let file_size = file.metadata().map_err(io_error)?.len();
        let (prefix, page) = match kind {
            NativeKind::Qq => (QQ_PREFIX as u64, QQ_PAGE),
            NativeKind::Wechat => (0, WECHAT_PAGE),
        };
        if file_size > MAX_NATIVE_BYTES || file_size <= prefix || (file_size - prefix) % page != 0 {
            return Err(invalid_snapshot());
        }
        let mut wal_name = path.as_os_str().to_os_string();
        wal_name.push("-wal");
        let wal = Path::new(&wal_name);
        let has_wal = wal.metadata().map(|stat| stat.len() > 0).unwrap_or(false);
        if has_wal {
            check_wal(wal, page)?;
        }
        let mut file = file;
        let mut cipher_path = path.to_path_buf();
        let mut workspace = None;
        let password = match kind {
            NativeKind::Qq => {
                let mut header = [0; QQ_PREFIX];
                file.read_exact(&mut header).map_err(io_error)?;
                let password = qq_password(identity, &header)?;
                let work = tempfile::tempdir_in(directory).map_err(io_error)?;
                cipher_path = work.path().join("messages.db");
                self.copy_exact(&mut file, &cipher_path, file_size - prefix)?;
                if has_wal {
                    let mut log = File::open(wal).map_err(io_error)?;
                    let length = log.metadata().map_err(io_error)?.len();
                    self.copy_exact(&mut log, &work.path().join("messages.db-wal"), length)?;
                }
                workspace = Some(work);
                password
            }
            NativeKind::Wechat => wechat_password(identity)?,
        };
        let db = open_cipher(&cipher_path, kind, &password)?;
        self.check()?;
        let cancelled = self.0.clone();
        db.progress_handler(1024, Some(move || cancelled.load(Ordering::Relaxed)));
        Ok((db, workspace))
    }

    fn copy_exact(&self, reader: &mut File, path: &Path, expected: u64) -> Result<(), SourceError> {
        let mut output = File::create(path).map_err(io_error)?;
        let mut input = reader.take(expected);
        let mut buffer = [0; 64 * 1024];
        loop {
            self.check()?;
            let size = input.read(&mut buffer).map_err(io_error)?;
            if size == 0 {
                break;
            }
            output.write_all(&buffer[..size]).map_err(io_error)?;
        }
        if input.limit() == 0 {
            Ok(())
        } else {
            Err(invalid_snapshot())
        }
    }
}

fn invalid_snapshot() -> SourceError {
    SourceError::Format("原库大小或结构不匹配，请重新读取完整快照".into())
}

fn io_error(_: std::io::Error) -> SourceError {
    SourceError::Read("无法读取或暂存原库快照".into())
}

fn check_wal(path: &Path, page: u64) -> Result<(), SourceError> {
    let mut file = File::open(path).map_err(io_error)?;
    if file.metadata().map_err(io_error)?.len() > MAX_NATIVE_BYTES {
        return Err(invalid_snapshot());
    }
    let mut header = [0; 12];
    file.read_exact(&mut header).map_err(io_error)?;
    let magic = u32::from_be_bytes(header[..4].try_into().unwrap());
    let page_size = u32::from_be_bytes(header[8..12].try_into().unwrap());
    if matches!(magic, 0x377f0682 | 0x377f0683) && u64::from(page_size) == page {
        Ok(())
    } else {
        Err(SourceError::Format(
            "原库 WAL 格式不匹配，已停止导入".into(),
        ))
    }
}

fn qq_password(identity: &str, header: &[u8]) -> Result<Zeroizing<String>, SourceError> {
    let valid_identity = identity.strip_prefix("u_").is_some_and(|suffix| {
        suffix.len() == 22
            && suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    });
    if !valid_identity || !header.starts_with(QQ_HEADER) {
        return Err(invalid_snapshot());
    }
    // The Android header stores the salt as an 8-byte protobuf field after the QQ_NT marker.
    let marker = b"QQ_NT DB";
    let salt = header
        .windows(marker.len())
        .position(|field| field == marker)
        .and_then(|start| {
            header[start + marker.len()..]
                .windows(10)
                .take(12)
                .find(|field| {
                    field[..2] == [0x12, 8] && field[2..].iter().all(u8::is_ascii_alphanumeric)
                })
        })
        .map(|field| &field[2..])
        .ok_or_else(invalid_snapshot)?;
    let uid_hash = Zeroizing::new(format!("{:x}", Md5::digest(identity.as_bytes())));
    let mut digest = Md5::new();
    digest.update(uid_hash.as_bytes());
    digest.update(salt);
    Ok(Zeroizing::new(format!("{:x}", digest.finalize())))
}

fn wechat_password(identity: &str) -> Result<Zeroizing<String>, SourceError> {
    identity.parse::<i32>().map_err(|_| invalid_snapshot())?;
    let mut digest = Md5::new();
    digest.update(b"1234567890ABCDEF");
    digest.update(identity.as_bytes());
    let full = Zeroizing::new(format!("{:x}", digest.finalize()));
    Ok(Zeroizing::new(full[..7].to_owned()))
}

fn open_cipher(path: &Path, kind: NativeKind, password: &str) -> Result<Connection, SourceError> {
    let failed = |_| SourceError::Format("原库无法解密或加密参数不匹配".into());
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(failed)?;
    configure_cipher(&db, kind, password).map_err(failed)?;
    db.execute_batch(
        "PRAGMA trusted_schema = OFF; PRAGMA query_only = ON;
         PRAGMA temp_store = MEMORY; PRAGMA cache_size = -8192;",
    )
    .map_err(failed)?;
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
        row.get::<_, i64>(0)
    })
    .map_err(failed)?;
    Ok(db)
}

fn configure_cipher(db: &Connection, kind: NativeKind, password: &str) -> rusqlite::Result<()> {
    // sqlite3_key copies the bytes before returning, so the credential never appears in SQL or logs.
    let code =
        unsafe { ffi::sqlite3_key(db.handle(), password.as_ptr().cast(), password.len() as i32) };
    if code != ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None));
    }
    match kind {
        NativeKind::Qq => db.execute_batch(
            "PRAGMA cipher_page_size = 4096; PRAGMA kdf_iter = 4000;
             PRAGMA cipher_hmac_algorithm = HMAC_SHA1;
             PRAGMA cipher_kdf_algorithm = PBKDF2_HMAC_SHA512;",
        ),
        NativeKind::Wechat => db.execute_batch("PRAGMA cipher_compatibility = 1;"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use analyzer_source::{ChatSource, Query};
    use std::fs;

    #[tokio::test]
    async fn qq_original_uses_ciphertext_and_committed_wal_without_changing_source() {
        const ACCOUNT: &str = "u_mIicAReWrdCB-kST6TXH7A";
        let directory = tempfile::tempdir().unwrap();
        let mut header = [0; QQ_PREFIX];
        header[..16].copy_from_slice(QQ_HEADER);
        header[32..46].copy_from_slice(b"QQ_NT DB!\0\0\0\x12\x08");
        header[46..54].copy_from_slice(b"6tPaJ9GP");
        let password = qq_password(ACCOUNT, &header).unwrap();
        assert_eq!(password.as_str(), "71c0dfcef3b5ceae7c4a1c68ca662f4a");
        let path = directory.path().join("cipher.db");
        let db = Connection::open(&path).unwrap();
        configure_cipher(&db, NativeKind::Qq, &password).unwrap();
        let schema = r#"("40001" INTEGER PRIMARY KEY, "40050" INTEGER, "40013" INTEGER, "40020" TEXT,
            "40033" INTEGER, "40021" TEXT, "40030" INTEGER, "40011" INTEGER, "40800" BLOB)"#;
        db.execute_batch(&format!(
            "CREATE TABLE c2c_msg_table {schema}; CREATE TABLE group_msg_table {schema};"
        ))
        .unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.execute(
            "INSERT INTO c2c_msg_table VALUES (1, 1790000000, 1, ?1, 1001, 'peer', 1002, 2, ?2)",
            rusqlite::params![
                ACCOUNT,
                crate::sqlite_snapshots::qq_test_text("真实加密链路测试")
            ],
        )
        .unwrap();
        let raw = directory.path().join("original.db");
        let mut bytes = header.to_vec();
        bytes.extend(fs::read(path).unwrap());
        fs::write(&raw, &bytes).unwrap();
        let wal = fs::read(directory.path().join("cipher.db-wal")).unwrap();
        fs::write(directory.path().join("original.db-wal"), &wal).unwrap();
        let task = NativeImport::default();
        assert!(
            task.load(NativeKind::Qq, &raw, "u_AAAAAAAAAAAAAAAAAAAAAA")
                .is_err()
        );
        let source = task.load(NativeKind::Qq, &raw, ACCOUNT).unwrap();
        let rows = source
            .query(&Query::default(), None, 20)
            .await
            .unwrap()
            .messages;
        assert!(rows[0].is_self);
        assert_eq!(
            rows[0].text_parts().collect::<Vec<_>>(),
            ["真实加密链路测试"]
        );
        assert_eq!(fs::read(&raw).unwrap(), bytes);
        assert_eq!(
            fs::read(directory.path().join("original.db-wal")).unwrap(),
            wal
        );
        task.cancel();
        assert!(task.load(NativeKind::Qq, &raw, ACCOUNT).is_err());
    }

    #[tokio::test]
    async fn opens_legacy_wechat_cipher_and_recognizes_text() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("EnMicroMsg.db");
        let password = wechat_password("314159265").unwrap();
        let db = Connection::open(&path).unwrap();
        configure_cipher(&db, NativeKind::Wechat, &password).unwrap();
        db.execute_batch("CREATE TABLE message (msgSvrId INTEGER, type INTEGER, isSend INTEGER, createTime INTEGER, talker TEXT, content TEXT);
            INSERT INTO message VALUES (1, 1, NULL, 1790000000000, 'test', '微信原库兼容测试');").unwrap();
        drop(db);
        let original = fs::read(&path).unwrap();
        let task = NativeImport::default();
        assert!(task.load(NativeKind::Wechat, &path, "12345").is_err());
        let source = task.load(NativeKind::Wechat, &path, "314159265").unwrap();
        let rows = source
            .query(&Query::default(), None, 20)
            .await
            .unwrap()
            .messages;
        assert!(!rows[0].is_self);
        assert_eq!(
            rows[0].text_parts().collect::<Vec<_>>(),
            ["微信原库兼容测试"]
        );
        assert_eq!(fs::read(path).unwrap(), original);
    }
}
