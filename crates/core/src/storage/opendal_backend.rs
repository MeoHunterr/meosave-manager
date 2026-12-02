use std::path::Path;

use async_trait::async_trait;
use opendal::{ErrorKind, Operator, services};

use crate::error::{Result, SaveManagerError};
use crate::storage::{CloudStorage, normalize_remote_path};

/// OpenDAL-backed cloud storage supporting S3-compatible (R2/B2/MinIO), WebDAV (Koofr/Nextcloud/InfiniCLOUD),
/// as well as in-memory and local filesystem mock backends for testing.
#[derive(Clone)]
pub struct OpendalStorage {
    op: Operator,
}

impl OpendalStorage {
    /// Build an S3-compatible storage backend (Cloudflare R2, Backblaze B2, MinIO, AWS S3) over `rustls`.
    pub fn s3(
        endpoint: &str,
        region: &str,
        bucket: &str,
        access_key: &str,
        secret_key: &str,
        root_path: Option<&str>,
    ) -> Result<Self> {
        let mut builder = services::S3::default()
            .endpoint(endpoint)
            .region(region)
            .bucket(bucket)
            .access_key_id(access_key)
            .secret_access_key(secret_key);

        if let Some(root) = root_path
            && !root.trim().is_empty()
        {
            builder = builder.root(root);
        }

        let op = Operator::new(builder)
            .map_err(|e| SaveManagerError::Cloud(format!("Failed initializing S3 backend: {e}")))?;
        Ok(Self { op })
    }

    /// Build a WebDAV storage backend (Koofr, Nextcloud, InfiniCLOUD) over `rustls`.
    pub fn webdav(
        endpoint: &str,
        username: &str,
        password: &str,
        root_path: Option<&str>,
    ) -> Result<Self> {
        let mut builder = services::Webdav::default()
            .endpoint(endpoint)
            .username(username)
            .password(password);

        if let Some(root) = root_path
            && !root.trim().is_empty()
        {
            builder = builder.root(root);
        }

        let op = Operator::new(builder).map_err(|e| {
            SaveManagerError::Cloud(format!("Failed initializing WebDAV backend: {e}"))
        })?;
        Ok(Self { op })
    }

    /// In-memory mock backend for fast isolated tests.
    pub fn memory() -> Result<Self> {
        let op = Operator::new(services::Memory::default()).map_err(|e| {
            SaveManagerError::Cloud(format!("Failed initializing Memory backend: {e}"))
        })?;
        Ok(Self { op })
    }

    /// Local filesystem mock backend for persistent integration tests.
    pub fn fs(root: impl AsRef<Path>) -> Result<Self> {
        std::fs::create_dir_all(root.as_ref())?;
        let builder = services::Fs::default().root(&root.as_ref().to_string_lossy());
        let op = Operator::new(builder)
            .map_err(|e| SaveManagerError::Cloud(format!("Failed initializing FS backend: {e}")))?;
        Ok(Self { op })
    }
}

#[async_trait]
impl CloudStorage for OpendalStorage {
    async fn put(&self, path: &str, data: Vec<u8>) -> Result<()> {
        let key = normalize_remote_path(path);
        self.op
            .write(&key, data)
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Upload failed for '{key}': {e}")))?;
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let key = normalize_remote_path(path);
        let buf = self.op.read(&key).await.map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                SaveManagerError::BackupNotFound(key.clone())
            } else {
                SaveManagerError::Cloud(format!("Download failed for '{key}': {e}"))
            }
        })?;
        Ok(buf.to_vec())
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let key = normalize_remote_path(path);
        match self.op.delete(&key).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(SaveManagerError::Cloud(format!(
                "Delete failed for '{key}': {e}"
            ))),
        }
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut norm = normalize_remote_path(prefix);
        if !norm.is_empty() && !norm.ends_with('/') {
            norm.push('/');
        }

        let entries = match self.op.list_with(&norm).recursive(true).await {
            Ok(list) => list,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(SaveManagerError::Cloud(format!(
                    "List failed for prefix '{norm}': {e}"
                )));
            }
        };

        let mut files = Vec::new();
        for entry in entries {
            if entry.metadata().mode().is_file() {
                files.push(normalize_remote_path(entry.path()));
            }
        }
        files.sort();
        Ok(files)
    }

    async fn exists(&self, path: &str) -> Result<bool> {
        let key = normalize_remote_path(path);
        self.op
            .exists(&key)
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Exists check failed for '{key}': {e}")))
    }

    async fn test_connection(&self) -> Result<()> {
        let probe_path = ".meosave-manager-probe";
        let payload = b"meosave-manager-ok".to_vec();
        self.put(probe_path, payload.clone()).await?;
        let read_back = self.get(probe_path).await?;
        let _ = self.delete(probe_path).await;
        if read_back != payload {
            return Err(SaveManagerError::Cloud(
                "Connection probe verification failed: payload mismatch".to_string(),
            ));
        }
        Ok(())
    }
}
