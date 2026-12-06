use std::path::Path;
use std::time::Duration;

use async_trait::async_trait;
use opendal::{ErrorKind, Operator, services};
use rand::RngCore;
use rand::rngs::OsRng;

use crate::error::{Result, SaveManagerError};
use crate::storage::{CloudStorage, normalize_remote_path};

const OPENDAL_OP_TIMEOUT: Duration = Duration::from_secs(120);

/// OpenDAL-backed cloud storage supporting S3-compatible (R2/B2/MinIO), WebDAV (Koofr/Nextcloud/InfiniCLOUD),
/// as well as in-memory and local filesystem mock backends for testing.
#[derive(Clone)]
pub struct OpendalStorage {
    op: Operator,
}

fn validate_cloud_endpoint(endpoint: &str, service_label: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(endpoint.trim()).map_err(|e| {
        SaveManagerError::Cloud(format!("Invalid {service_label} endpoint URL: {e}"))
    })?;
    match parsed.scheme() {
        "https" => Ok(()),
        "http" => {
            let is_loopback = matches!(
                parsed.host_str(),
                Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
            );
            if is_loopback {
                Ok(())
            } else {
                Err(SaveManagerError::Cloud(format!(
                    "{service_label} endpoint must use https:// for non-local hosts"
                )))
            }
        }
        other => Err(SaveManagerError::Cloud(format!(
            "Unsupported {service_label} endpoint scheme '{other}' (expected https://)"
        ))),
    }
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
        validate_cloud_endpoint(endpoint, "S3")?;
        // OpenDAL 0.59 requires explicit HTTP transport registration when default-features are disabled.
        opendal::install_default();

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
        validate_cloud_endpoint(endpoint, "WebDAV")?;
        opendal::install_default();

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
        tokio::time::timeout(OPENDAL_OP_TIMEOUT, self.op.write(&key, data))
            .await
            .map_err(|_| SaveManagerError::Cloud(format!("Upload timed out for '{key}'")))?
            .map_err(|e| SaveManagerError::Cloud(format!("Upload failed for '{key}': {e}")))?;
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let key = normalize_remote_path(path);
        let buf = tokio::time::timeout(OPENDAL_OP_TIMEOUT, self.op.read(&key))
            .await
            .map_err(|_| SaveManagerError::Cloud(format!("Download timed out for '{key}'")))?
            .map_err(|e| {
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
        match tokio::time::timeout(OPENDAL_OP_TIMEOUT, self.op.delete(&key))
            .await
            .map_err(|_| SaveManagerError::Cloud(format!("Delete timed out for '{key}'")))?
        {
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

        let entries = match tokio::time::timeout(
            OPENDAL_OP_TIMEOUT,
            self.op.list_with(&norm).recursive(true),
        )
        .await
        .map_err(|_| SaveManagerError::Cloud(format!("List timed out for prefix '{norm}'")))?
        {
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
        tokio::time::timeout(OPENDAL_OP_TIMEOUT, self.op.exists(&key))
            .await
            .map_err(|_| SaveManagerError::Cloud(format!("Exists check timed out for '{key}'")))?
            .map_err(|e| SaveManagerError::Cloud(format!("Exists check failed for '{key}': {e}")))
    }

    async fn test_connection(&self) -> Result<()> {
        let mut nonce = [0u8; 8];
        OsRng.fill_bytes(&mut nonce);
        let probe_path = format!(".meosave-manager-probe-{:016x}", u64::from_le_bytes(nonce));
        let payload = b"meosave-manager-ok".to_vec();
        self.put(&probe_path, payload.clone()).await?;
        let read_back = self.get(&probe_path).await?;
        let _ = self.delete(&probe_path).await;
        if read_back != payload {
            return Err(SaveManagerError::Cloud(
                "Connection probe verification failed: payload mismatch".to_string(),
            ));
        }
        Ok(())
    }
}
