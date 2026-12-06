use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use image::ImageFormat;
use image::imageops::FilterType;
use reqwest::Client;
use serde::Deserialize;
use tempfile::Builder;

use crate::error::{Result, SaveManagerError};
use crate::paths::AppPaths;

const STEAM_USER_AGENT: &str = concat!("meosave-manager/", env!("CARGO_PKG_VERSION"));
const MAX_COVER_WIDTH: u32 = 460;
const MAX_COVER_DOWNLOAD_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct SteamSearchItem {
    pub appid: u32,
    pub name: String,
    pub tiny_image: Option<String>,
}

#[derive(Deserialize)]
struct SteamSearchResponse {
    #[serde(default)]
    items: Vec<SteamSearchRawItem>,
}

#[derive(Deserialize)]
struct SteamSearchRawItem {
    id: u32,
    name: String,
    #[serde(default)]
    tiny_image: Option<String>,
}

fn build_http_client() -> Result<Client> {
    Client::builder()
        .user_agent(STEAM_USER_AGENT)
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| SaveManagerError::Cloud(format!("Failed building HTTP client: {e}")))
}

/// Query Steam's public Store Search API (no API key required, pure `rustls`) for game name autocomplete.
pub async fn search_steam_games(query: &str) -> Result<Vec<SteamSearchItem>> {
    let trimmed = query.trim();
    if trimmed.len() < 2 {
        return Ok(Vec::new());
    }

    let client = build_http_client()?;
    let resp = client
        .get("https://store.steampowered.com/api/storesearch/")
        .query(&[("term", trimmed), ("l", "english"), ("cc", "US")])
        .send()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Steam search request failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(SaveManagerError::Cloud(format!(
            "Steam search returned status {}",
            resp.status()
        )));
    }

    let parsed: SteamSearchResponse = resp
        .json()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Invalid Steam search JSON: {e}")))?;

    Ok(parsed
        .items
        .into_iter()
        .take(8)
        .map(|item| SteamSearchItem {
            appid: item.id,
            name: item.name,
            tiny_image: item.tiny_image,
        })
        .collect())
}

/// Download a game's high-resolution Steam Header Capsule (`header.jpg`, falling back to `tiny_image`)
/// and cache it atomically at `~/.local/share/meosave-manager/covers/{game_id}.jpg`.
pub async fn download_steam_cover(
    paths: &AppPaths,
    game_id: &str,
    appid: u32,
    tiny_image_fallback: Option<&str>,
) -> Result<PathBuf> {
    crate::paths::validate_safe_id(game_id, "game id")?;
    let client = build_http_client()?;
    let primary_url = format!(
        "https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/{appid}/header.jpg"
    );

    let mut bytes = fetch_image_bytes(&client, &primary_url).await.ok();
    if bytes.is_none()
        && let Some(fallback) = tiny_image_fallback
        && is_allowed_steam_cover_url(fallback.trim())
    {
        bytes = fetch_image_bytes(&client, fallback.trim()).await.ok();
    }

    let img_bytes = bytes.ok_or_else(|| {
        SaveManagerError::Cloud(format!(
            "Could not download Steam cover image for AppID {appid}"
        ))
    })?;

    let paths_owned = paths.clone();
    let gid_owned = game_id.to_string();
    tokio::task::spawn_blocking(move || {
        let optimized_jpeg = downscale_cover_to_jpeg(&img_bytes).unwrap_or(img_bytes);

        let covers_dir = paths_owned.covers_dir();
        fs::create_dir_all(&covers_dir)?;
        let dest = paths_owned.game_cover_file(&gid_owned);

        let mut tmp = Builder::new()
            .prefix(".cover-")
            .suffix(".tmp")
            .tempfile_in(&covers_dir)?;
        tmp.write_all(&optimized_jpeg)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&dest).map_err(|e| e.error)?;

        Ok(dest)
    })
    .await
    .map_err(|e| SaveManagerError::Archive(format!("Background cover processing failed: {e}")))?
}

fn is_allowed_steam_cover_url(raw: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    lower == "steamstatic.com"
        || lower.ends_with(".steamstatic.com")
        || lower == "steampowered.com"
        || lower.ends_with(".steampowered.com")
        || lower.ends_with(".akamaihd.net")
}

/// Copy & downscale a user-selected custom cover image (max width 460px) into `~/.local/share/save-manager/covers/`.
pub fn install_custom_cover(paths: &AppPaths, game_id: &str, src_image: &Path) -> Result<PathBuf> {
    if !src_image.is_file() {
        return Err(SaveManagerError::InvalidPath {
            path: src_image.to_path_buf(),
            reason: "selected cover file does not exist".to_string(),
        });
    }
    let covers_dir = paths.covers_dir();
    fs::create_dir_all(&covers_dir)?;

    let raw = fs::read(src_image)?;
    if let Ok(optimized) = downscale_cover_to_jpeg(&raw) {
        let dest = paths.game_cover_file(game_id);
        let mut tmp = Builder::new()
            .prefix(".cover-")
            .suffix(".tmp")
            .tempfile_in(&covers_dir)?;
        tmp.write_all(&optimized)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&dest).map_err(|e| e.error)?;
        return Ok(dest);
    }

    let ext = src_image
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "jpg" | "jpeg" | "png" | "webp"))
        .unwrap_or_else(|| "jpg".to_string());

    let dest = covers_dir.join(format!("{game_id}.{ext}"));
    fs::copy(src_image, &dest)?;
    Ok(dest)
}

/// Resize any cover image wider than `460px` and re-encode as compact JPEG to minimize disk & texture RAM.
fn downscale_cover_to_jpeg(raw: &[u8]) -> Result<Vec<u8>> {
    let img = image::load_from_memory(raw)
        .map_err(|e| SaveManagerError::Archive(format!("Invalid cover image: {e}")))?;
    let resized = if img.width() > MAX_COVER_WIDTH {
        let new_h = ((img.height() as f32) * (MAX_COVER_WIDTH as f32 / img.width() as f32))
            .round()
            .max(1.0) as u32;
        img.resize_exact(MAX_COVER_WIDTH, new_h, FilterType::Triangle)
    } else {
        img
    };

    let mut out = Cursor::new(Vec::new());
    resized
        .to_rgb8()
        .write_to(&mut out, ImageFormat::Jpeg)
        .map_err(|e| SaveManagerError::Archive(format!("Failed encoding cover JPEG: {e}")))?;
    Ok(out.into_inner())
}

async fn fetch_image_bytes(client: &Client, url: &str) -> Result<Vec<u8>> {
    let mut resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Cover download failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(SaveManagerError::Cloud(format!(
            "Cover download returned {}",
            resp.status()
        )));
    }

    if let Some(len) = resp.content_length()
        && len as usize > MAX_COVER_DOWNLOAD_BYTES
    {
        return Err(SaveManagerError::Cloud(
            "Cover image exceeds 5 MiB download limit".into(),
        ));
    }

    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| SaveManagerError::Cloud(format!("Failed reading cover bytes: {e}")))?
    {
        if out.len().saturating_add(chunk.len()) > MAX_COVER_DOWNLOAD_BYTES {
            return Err(SaveManagerError::Cloud(
                "Cover image exceeds 5 MiB download limit".into(),
            ));
        }
        out.extend_from_slice(&chunk);
    }
    if out.is_empty() {
        return Err(SaveManagerError::Cloud("Empty cover image response".into()));
    }
    Ok(out)
}
