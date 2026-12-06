use std::fmt;
use std::time::Duration;

use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};

use crate::error::{Result, SaveManagerError};

const USER_AGENT: &str = concat!("meosave-manager/", env!("CARGO_PKG_VERSION"));
const DEFAULT_VAULT_REPO: &str = "meosave-manager-vault";
const LEGACY_VAULT_REPO: &str = "save-manager-vault";

/// Built-in GitHub OAuth App Client ID for meosave-manager (Device Flow enabled).
pub const DEFAULT_GITHUB_CLIENT_ID: &str = "Ov23liBY6k3uOUhprtUK";
/// Optional build-time override (`MEOSAVE_GITHUB_CLIENT_ID`).
pub const BUILTIN_GITHUB_CLIENT_ID: Option<&str> = option_env!("MEOSAVE_GITHUB_CLIENT_ID");

#[derive(Clone)]
pub struct DeviceCodeChallenge {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

impl fmt::Debug for DeviceCodeChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCodeChallenge")
            .field("device_code", &"[REDACTED]")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

#[derive(Clone)]
pub struct GitHubDeviceAuthResult {
    pub token: String,
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub repo_created: bool,
}

impl fmt::Debug for GitHubDeviceAuthResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubDeviceAuthResult")
            .field("token", &"[REDACTED]")
            .field("owner", &self.owner)
            .field("repo", &self.repo)
            .field("branch", &self.branch)
            .field("repo_created", &self.repo_created)
            .finish()
    }
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    device_code: Option<String>,
    user_code: Option<String>,
    verification_uri: Option<String>,
    expires_in: Option<u64>,
    interval: Option<u64>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Deserialize)]
struct AccessTokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
    interval: Option<u64>,
}

#[derive(Deserialize)]
struct GitHubUser {
    login: String,
}

#[derive(Deserialize)]
struct GitHubRepoMeta {
    default_branch: Option<String>,
}

#[derive(Serialize)]
struct CreateRepoRequest<'a> {
    name: &'a str,
    description: &'a str,
    private: bool,
    auto_init: bool,
}

fn build_client() -> Result<Client> {
    Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| SaveManagerError::Cloud(format!("Failed building HTTP client: {e}")))
}

/// Resolve the GitHub OAuth App Client ID from explicit override, env var, build-time override, or built-in default.
pub fn resolve_client_id(override_id: Option<&str>) -> Option<String> {
    if let Some(id) = override_id
        && !id.trim().is_empty()
    {
        return Some(id.trim().to_string());
    }
    for key in ["MEOSAVE_GITHUB_CLIENT_ID", "SAVE_MANAGER_GITHUB_CLIENT_ID"] {
        if let Ok(env_id) = std::env::var(key)
            && !env_id.trim().is_empty()
        {
            return Some(env_id.trim().to_string());
        }
    }
    if let Some(id) = BUILTIN_GITHUB_CLIENT_ID
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(id.to_string());
    }
    Some(DEFAULT_GITHUB_CLIENT_ID.to_string())
}

/// Step 1 of RFC 8628 GitHub OAuth Device Flow: request a short `user_code` and verification URL.
pub async fn request_device_code(client_id: &str) -> Result<DeviceCodeChallenge> {
    let client = build_client()?;
    let resp = client
        .post("https://github.com/login/device/code")
        .header(header::ACCEPT, "application/json")
        .form(&[("client_id", client_id), ("scope", "repo")])
        .send()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("GitHub Device Flow request failed: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(SaveManagerError::Cloud(format!(
            "GitHub Device Flow failed ({status}): {body}"
        )));
    }

    let parsed: DeviceCodeResponse = resp
        .json()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Invalid Device Flow JSON: {e}")))?;

    if let Some(err) = parsed.error {
        let desc = parsed.error_description.unwrap_or_default();
        return Err(SaveManagerError::Cloud(format!(
            "GitHub Device Flow error ({err}): {desc}"
        )));
    }

    Ok(DeviceCodeChallenge {
        device_code: parsed
            .device_code
            .ok_or_else(|| SaveManagerError::Cloud("Missing device_code in response".into()))?,
        user_code: parsed
            .user_code
            .ok_or_else(|| SaveManagerError::Cloud("Missing user_code in response".into()))?,
        verification_uri: parsed
            .verification_uri
            .unwrap_or_else(|| "https://github.com/login/device".to_string()),
        expires_in: parsed.expires_in.unwrap_or(900),
        interval: parsed.interval.unwrap_or(5).max(5),
    })
}

/// Step 2 of GitHub OAuth Device Flow: poll until the user authorizes on `github.com/login/device`,
/// then fetch their username and auto-create a private vault repository if absent.
pub async fn poll_and_provision_vault(
    client_id: &str,
    challenge: &DeviceCodeChallenge,
    repo_name: Option<&str>,
) -> Result<GitHubDeviceAuthResult> {
    let client = build_client()?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(challenge.expires_in);
    let mut poll_interval = Duration::from_secs(challenge.interval.max(5));

    let mut consecutive_transient_errors = 0u32;
    let access_token = loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(SaveManagerError::Cloud(
                "GitHub login timed out. Please try again.".to_string(),
            ));
        }

        tokio::time::sleep(poll_interval).await;

        let resp = match client
            .post("https://github.com/login/oauth/access_token")
            .header(header::ACCEPT, "application/json")
            .form(&[
                ("client_id", client_id),
                ("device_code", challenge.device_code.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ])
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if consecutive_transient_errors < 5 => {
                consecutive_transient_errors += 1;
                let _ = e;
                continue;
            }
            Err(e) => {
                return Err(SaveManagerError::Cloud(format!(
                    "GitHub token poll failed: {e}"
                )));
            }
        };

        if resp.status().is_server_error() && consecutive_transient_errors < 5 {
            consecutive_transient_errors += 1;
            continue;
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(SaveManagerError::Cloud(format!(
                "GitHub token poll returned {status}: {body}"
            )));
        }
        consecutive_transient_errors = 0;

        let parsed: AccessTokenResponse = resp
            .json()
            .await
            .map_err(|e| SaveManagerError::Cloud(format!("Invalid token poll JSON: {e}")))?;

        if let Some(tok) = parsed.access_token
            && !tok.is_empty()
        {
            break tok;
        }

        match parsed.error.as_deref() {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                poll_interval =
                    Duration::from_secs(parsed.interval.unwrap_or(poll_interval.as_secs() + 5));
            }
            Some("expired_token") => {
                return Err(SaveManagerError::Cloud(
                    "Verification code expired. Please start login again.".to_string(),
                ));
            }
            Some("access_denied") => {
                return Err(SaveManagerError::Cloud(
                    "GitHub authorization was cancelled.".to_string(),
                ));
            }
            Some(other) => {
                let desc = parsed.error_description.unwrap_or_default();
                return Err(SaveManagerError::Cloud(format!(
                    "GitHub login failed ({other}): {desc}"
                )));
            }
            None => {
                return Err(SaveManagerError::Cloud(
                    "Unexpected empty response from GitHub OAuth".to_string(),
                ));
            }
        }
    };

    let owner = fetch_authenticated_login(&client, &access_token).await?;
    let target_repo = repo_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_VAULT_REPO);
    let (resolved_repo, branch, repo_created) =
        ensure_private_vault_repo(&client, &access_token, &owner, target_repo).await?;

    Ok(GitHubDeviceAuthResult {
        token: access_token,
        owner,
        repo: resolved_repo,
        branch,
        repo_created,
    })
}

async fn fetch_authenticated_login(client: &Client, token: &str) -> Result<String> {
    let resp = client
        .get("https://api.github.com/user")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Failed fetching GitHub user: {e}")))?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(SaveManagerError::Cloud(format!(
            "Failed fetching GitHub profile ({status}): {body}"
        )));
    }

    let user: GitHubUser = resp
        .json()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Invalid GitHub user JSON: {e}")))?;
    Ok(user.login)
}

async fn ensure_private_vault_repo(
    client: &Client,
    token: &str,
    owner: &str,
    repo: &str,
) -> Result<(String, String, bool)> {
    let enc_owner = percent_encode_segment(owner);
    let enc_repo = percent_encode_segment(repo);
    let check_url = format!("https://api.github.com/repos/{enc_owner}/{enc_repo}");
    let resp = client
        .get(&check_url)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Failed checking GitHub repo: {e}")))?;

    if resp.status().is_success() {
        let meta: GitHubRepoMeta = resp.json().await.unwrap_or(GitHubRepoMeta {
            default_branch: Some("main".to_string()),
        });
        return Ok((
            repo.to_string(),
            meta.default_branch.unwrap_or_else(|| "main".to_string()),
            false,
        ));
    }

    if resp.status() != StatusCode::NOT_FOUND {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(SaveManagerError::Cloud(format!(
            "Could not inspect GitHub repo ({status}): {body}"
        )));
    }

    // Reuse an existing legacy `save-manager-vault` repo if present so existing vaults stay accessible.
    if repo == DEFAULT_VAULT_REPO {
        let legacy_url = format!(
            "https://api.github.com/repos/{enc_owner}/{}",
            percent_encode_segment(LEGACY_VAULT_REPO)
        );
        if let Ok(legacy_resp) = client
            .get(&legacy_url)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .send()
            .await
            && legacy_resp.status().is_success()
        {
            let meta: GitHubRepoMeta = legacy_resp.json().await.unwrap_or(GitHubRepoMeta {
                default_branch: Some("main".to_string()),
            });
            return Ok((
                LEGACY_VAULT_REPO.to_string(),
                meta.default_branch.unwrap_or_else(|| "main".to_string()),
                false,
            ));
        }
    }

    let create_body = CreateRepoRequest {
        name: repo,
        description: "meosave-manager encrypted game save cloud vault",
        private: true,
        auto_init: true,
    };

    let create_resp = client
        .post("https://api.github.com/user/repos")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .json(&create_body)
        .send()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Failed creating private repo: {e}")))?;

    if !create_resp.status().is_success() {
        let status = create_resp.status();
        let body = create_resp.text().await.unwrap_or_default();
        return Err(SaveManagerError::Cloud(format!(
            "Failed creating private repository '{repo}' ({status}): {body}"
        )));
    }

    let meta: GitHubRepoMeta = create_resp.json().await.unwrap_or(GitHubRepoMeta {
        default_branch: Some("main".to_string()),
    });
    Ok((
        repo.to_string(),
        meta.default_branch.unwrap_or_else(|| "main".to_string()),
        true,
    ))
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
