use std::time::Duration;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};

use crate::error::{Result, SaveManagerError};
use crate::storage::{CloudStorage, normalize_remote_path};

const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const USER_AGENT: &str = concat!("meosave-manager/", env!("CARGO_PKG_VERSION"));
const GITHUB_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const GITHUB_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// GitHub Contents API hard-rejects blobs above 100 MiB (95 MiB margin accounts for overhead).
const GITHUB_MAX_BLOB_BYTES: usize = 95 * 1024 * 1024;
/// GitHub recommended soft size limit per repository (1,024 MiB = 1 GiB).
pub const GITHUB_RECOMMENDED_LIMIT_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubQuotaInfo {
    pub repo_full_name: String,
    pub used_bytes: u64,
    pub recommended_limit_bytes: u64,
}

impl GitHubQuotaInfo {
    pub fn remaining_bytes(&self) -> u64 {
        self.recommended_limit_bytes.saturating_sub(self.used_bytes)
    }

    pub fn used_mb(&self) -> f64 {
        self.used_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn remaining_mb(&self) -> f64 {
        self.remaining_bytes() as f64 / (1024.0 * 1024.0)
    }

    pub fn limit_mb(&self) -> f64 {
        self.recommended_limit_bytes as f64 / (1024.0 * 1024.0)
    }

    pub fn usage_ratio(&self) -> f32 {
        if self.recommended_limit_bytes == 0 {
            return 0.0;
        }
        (self.used_bytes as f64 / self.recommended_limit_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

/// GitHub Private Repository backend powered by `reqwest` (`rustls`) and GitHub Contents / Git Data APIs.
/// Uses `Accept: application/vnd.github.raw` on downloads to support save archives up to 100 MB
/// (bypassing the 1 MB limit of the JSON Base64 `content` field).
#[derive(Clone)]
pub struct GitHubStorage {
    client: Client,
    token: String,
    owner: String,
    repo: String,
    branch: String,
    api_base: String,
}

impl GitHubStorage {
    pub fn new(
        token: impl Into<String>,
        owner: impl Into<String>,
        repo: impl Into<String>,
        branch: impl Into<String>,
    ) -> Result<Self> {
        Self::with_api_base(token, owner, repo, branch, DEFAULT_GITHUB_API_BASE)
    }

    pub fn with_api_base(
        token: impl Into<String>,
        owner: impl Into<String>,
        repo: impl Into<String>,
        branch: impl Into<String>,
        api_base: impl Into<String>,
    ) -> Result<Self> {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(GITHUB_CONNECT_TIMEOUT)
            .timeout(GITHUB_REQUEST_TIMEOUT)
            .build()
            .map_err(|e| {
                SaveManagerError::Cloud(format!("Failed building GitHub HTTP client: {e}"))
            })?;

        Ok(Self {
            client,
            token: token.into(),
            owner: owner.into(),
            repo: repo.into(),
            branch: branch.into(),
            api_base: api_base.into().trim_end_matches('/').to_string(),
        })
    }

    fn repo_api_prefix(&self) -> String {
        format!(
            "{}/repos/{}/{}",
            self.api_base,
            percent_encode_segment(&self.owner),
            percent_encode_segment(&self.repo),
        )
    }

    fn contents_url(&self, path: &str) -> String {
        let key = normalize_remote_path(path);
        let encoded = encode_path_segments(&key);
        format!("{}/contents/{}", self.repo_api_prefix(), encoded)
    }

    fn encoded_branch(&self) -> String {
        percent_encode_segment(&self.branch)
    }

    fn auth_header(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Fetch the Git blob SHA for an existing path, or `None` if it does not exist.
    async fn fetch_file_sha(&self, path: &str) -> Result<Option<String>> {
        let url = format!("{}?ref={}", self.contents_url(path), self.encoded_branch());
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("GitHub metadata request failed: {e}")))?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub metadata lookup failed ({status}): {body}"
            )));
        }

        let meta: GitHubContentMeta = resp
            .json()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Invalid GitHub metadata JSON: {e}")))?;
        Ok(Some(meta.sha))
    }

    /// Fallback download via Git Blobs API with raw accept header when needed.
    async fn download_blob_raw(&self, sha: &str) -> Result<Vec<u8>> {
        let url = format!(
            "{}/git/blobs/{}",
            self.repo_api_prefix(),
            percent_encode_segment(sha)
        );
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github.raw")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("GitHub blob download failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub blob download failed ({status}): {body}"
            )));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Failed reading blob bytes: {e}")))?;
        Ok(bytes.to_vec())
    }

    /// Query GitHub repository storage usage against the 1 GB soft limit.
    /// Combines `GET /repos/{owner}/{repo}` (`size` in KiB) with the live recursive Git tree blob sum
    /// so newly pushed saves are reflected immediately without waiting for GitHub's cached repo size.
    pub async fn fetch_repo_quota(&self) -> Result<GitHubQuotaInfo> {
        let url = self.repo_api_prefix();
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("GitHub quota lookup failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub quota lookup failed ({status}): {text}"
            )));
        }

        let info: GitHubRepoInfo = resp
            .json()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Invalid GitHub repo JSON: {e}")))?;

        let repo_meta_bytes = info.size.unwrap_or(0).saturating_mul(1024);
        let live_tree_bytes = self.fetch_live_tree_bytes().await.unwrap_or(0);
        let used_bytes = repo_meta_bytes.max(live_tree_bytes);

        Ok(GitHubQuotaInfo {
            repo_full_name: format!("{}/{}", self.owner, self.repo),
            used_bytes,
            recommended_limit_bytes: GITHUB_RECOMMENDED_LIMIT_BYTES,
        })
    }

    async fn fetch_live_tree_bytes(&self) -> Option<u64> {
        let url = format!(
            "{}/git/trees/{}?recursive=1",
            self.repo_api_prefix(),
            self.encoded_branch()
        );
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .ok()?;

        if !resp.status().is_success() {
            return None;
        }
        let tree: GitHubTreeResponse = resp.json().await.ok()?;
        let total = tree
            .tree
            .into_iter()
            .filter(|e| e.entry_type == "blob")
            .filter_map(|e| e.size)
            .fold(0u64, u64::saturating_add);
        Some(total)
    }
}

#[derive(Deserialize)]
struct GitHubContentMeta {
    sha: String,
}

#[derive(Serialize)]
struct GitHubPutBody<'a> {
    message: String,
    content: String,
    branch: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha: Option<String>,
}

#[derive(Serialize)]
struct GitHubDeleteBody<'a> {
    message: String,
    sha: String,
    branch: &'a str,
}

#[derive(Deserialize)]
struct GitHubTreeResponse {
    tree: Vec<GitHubTreeEntry>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct GitHubTreeEntry {
    path: String,
    #[serde(rename = "type")]
    entry_type: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Deserialize)]
struct GitHubRepoInfo {
    #[serde(default)]
    size: Option<u64>,
    permissions: Option<GitHubRepoPermissions>,
}

#[derive(Deserialize)]
struct GitHubRepoPermissions {
    push: Option<bool>,
}

#[async_trait]
impl CloudStorage for GitHubStorage {
    async fn put(&self, path: &str, data: Vec<u8>) -> Result<()> {
        let key = normalize_remote_path(path);
        if data.len() > GITHUB_MAX_BLOB_BYTES {
            return Err(SaveManagerError::Cloud(format!(
                "Archive '{key}' ({:.1} MiB) exceeds GitHub's single-file upload limit (~95 MiB). Consider Cloudflare R2, Backblaze B2, or WebDAV for very large saves.",
                data.len() as f64 / (1024.0 * 1024.0)
            )));
        }
        let existing_sha = self.fetch_file_sha(&key).await?;
        let encoded = BASE64_STANDARD.encode(&data);

        let body = GitHubPutBody {
            message: format!("meosave-manager: update {key}"),
            content: encoded,
            branch: &self.branch,
            sha: existing_sha,
        };

        let resp = self
            .client
            .put(self.contents_url(&key))
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                SaveManagerError::Cloud(format!("GitHub upload failed for '{key}': {e}"))
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub upload failed for '{key}' ({status}): {text}"
            )));
        }

        Ok(())
    }

    async fn get(&self, path: &str) -> Result<Vec<u8>> {
        let key = normalize_remote_path(path);
        let url = format!("{}?ref={}", self.contents_url(&key), self.encoded_branch());

        // Request raw binary directly (`Accept: application/vnd.github.raw`) to support files 1MB..100MB.
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github.raw")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| {
                SaveManagerError::Cloud(format!("GitHub download failed for '{key}': {e}"))
            })?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Err(SaveManagerError::BackupNotFound(key));
        }

        // If GitHub rejects direct contents download with 403/too_large, fall back to Git Blobs API.
        if resp.status() == StatusCode::FORBIDDEN
            && let Ok(Some(sha)) = self.fetch_file_sha(&key).await
        {
            return self.download_blob_raw(&sha).await;
        }

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub download failed for '{key}' ({status}): {text}"
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Failed reading response body: {e}")))?;
        Ok(bytes.to_vec())
    }

    async fn delete(&self, path: &str) -> Result<()> {
        let key = normalize_remote_path(path);
        let Some(sha) = self.fetch_file_sha(&key).await? else {
            return Ok(());
        };

        let body = GitHubDeleteBody {
            message: format!("meosave-manager: delete {key}"),
            sha,
            branch: &self.branch,
        };

        let resp = self
            .client
            .delete(self.contents_url(&key))
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&body)
            .send()
            .await
            .map_err(|e| {
                SaveManagerError::Cloud(format!("GitHub delete failed for '{key}': {e}"))
            })?;

        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(());
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub delete failed for '{key}' ({status}): {text}"
            )));
        }
        Ok(())
    }

    async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let mut norm = normalize_remote_path(prefix);
        if !norm.is_empty() && !norm.ends_with('/') {
            norm.push('/');
        }

        // Use Git Trees API (recursive=1) to list all matching files in one API call.
        let url = format!(
            "{}/git/trees/{}?recursive=1",
            self.repo_api_prefix(),
            self.encoded_branch()
        );
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("GitHub tree list failed: {e}")))?;

        // Empty repositories return 404 or 409 (Git Repository is empty).
        if resp.status() == StatusCode::NOT_FOUND || resp.status() == StatusCode::CONFLICT {
            return Ok(Vec::new());
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub tree list failed ({status}): {text}"
            )));
        }

        let tree_resp: GitHubTreeResponse = resp
            .json()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Invalid GitHub tree JSON: {e}")))?;

        if tree_resp.truncated {
            return Err(SaveManagerError::Cloud(
                "GitHub repository tree response was truncated; repository has too many objects"
                    .to_string(),
            ));
        }

        let mut files: Vec<String> = tree_resp
            .tree
            .into_iter()
            .filter(|e| e.entry_type == "blob")
            .map(|e| normalize_remote_path(&e.path))
            .filter(|p| norm.is_empty() || p.starts_with(&norm))
            .collect();
        files.sort();
        Ok(files)
    }

    async fn exists(&self, path: &str) -> Result<bool> {
        Ok(self.fetch_file_sha(path).await?.is_some())
    }

    async fn test_connection(&self) -> Result<()> {
        let url = self.repo_api_prefix();
        let resp = self
            .client
            .get(&url)
            .header(header::AUTHORIZATION, self.auth_header())
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("GitHub connection test failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub connection test failed ({status}): {text}"
            )));
        }

        if let Ok(info) = resp.json::<GitHubRepoInfo>().await
            && let Some(perms) = info.permissions
            && perms.push == Some(false)
        {
            return Err(SaveManagerError::Cloud(
                "GitHub token does not have push/write permission to this repository".to_string(),
            ));
        }

        Ok(())
    }
}

fn encode_path_segments(path: &str) -> String {
    path.split('/')
        .map(percent_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn percent_encode_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for byte in seg.bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}
