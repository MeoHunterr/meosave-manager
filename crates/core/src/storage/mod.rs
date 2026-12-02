pub mod github_backend;
pub mod opendal_backend;

use std::sync::Arc;

use async_trait::async_trait;

use crate::error::Result;
use crate::model::CloudBackendConfig;

pub use github_backend::{GITHUB_RECOMMENDED_LIMIT_BYTES, GitHubQuotaInfo, GitHubStorage};
pub use opendal_backend::OpendalStorage;

/// Unified async cloud storage abstraction implemented across S3, WebDAV, GitHub, and Mock backends.
#[async_trait]
pub trait CloudStorage: Send + Sync {
    async fn put(&self, path: &str, data: Vec<u8>) -> Result<()>;
    async fn get(&self, path: &str) -> Result<Vec<u8>>;
    async fn delete(&self, path: &str) -> Result<()>;
    async fn list(&self, prefix: &str) -> Result<Vec<String>>;
    async fn exists(&self, path: &str) -> Result<bool>;
    async fn test_connection(&self) -> Result<()>;
}

/// Normalize a remote object key (no leading slash, forward slashes only).
pub fn normalize_remote_path(path: &str) -> String {
    path.trim_start_matches('/').to_string()
}

/// Construct a concrete `CloudStorage` implementation from user vault configuration.
pub fn build_storage(config: &CloudBackendConfig) -> Result<Arc<dyn CloudStorage>> {
    match config {
        CloudBackendConfig::S3 {
            endpoint,
            region,
            bucket,
            access_key,
            secret_key,
            root_path,
        } => {
            let storage = OpendalStorage::s3(
                endpoint,
                region,
                bucket,
                access_key,
                secret_key,
                root_path.as_deref(),
            )?;
            Ok(Arc::new(storage))
        }
        CloudBackendConfig::WebDav {
            endpoint,
            username,
            password,
            root_path,
        } => {
            let storage =
                OpendalStorage::webdav(endpoint, username, password, root_path.as_deref())?;
            Ok(Arc::new(storage))
        }
        CloudBackendConfig::GitHub {
            token,
            owner,
            repo,
            branch,
        } => {
            let storage = GitHubStorage::new(token, owner, repo, branch)?;
            Ok(Arc::new(storage))
        }
    }
}
