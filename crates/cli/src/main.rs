use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use save_manager_core::{
    BackupOutcome, CloudBackendConfig, EncryptionConfig, Result, SaveManager, SaveManagerError,
    VaultConfig, scheduler,
};

#[derive(Debug, Parser)]
#[command(
    name = "save-manager-cli",
    version,
    about = "Lightweight, cross-distro Linux game save backup & cloud vault sync tool"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Track a new game save file or directory
    Add {
        /// Display name of the game
        name: String,
        /// Path to a single save file or save directory
        path: PathBuf,
        /// Glob patterns to ignore (repeatable, e.g. --ignore '*.log' --ignore '*.tmp')
        #[arg(long = "ignore")]
        ignore_patterns: Vec<String>,
        /// Maximum number of rolling backups to keep (default: 5)
        #[arg(long)]
        max_backups: Option<usize>,
    },
    /// Remove a tracked game from Save Manager
    Remove {
        /// Game ID or name
        game: String,
        /// Also delete local backup archives for this game
        #[arg(long)]
        delete_backups: bool,
    },
    /// List all tracked games and their status
    List,
    /// Link a game (e.g. an unlinked game pulled from a cloud vault) to a local path
    Link {
        /// Game ID or name
        game: String,
        /// Local file or directory path on this machine
        new_path: PathBuf,
    },
    /// Create a deduplicated `.tar.zst` backup (optionally syncing to cloud vault)
    Backup(BackupArgs),
    /// Safely restore a game save (creates an automatic pre-restore safety snapshot first)
    Restore {
        /// Game ID or name
        game: String,
        /// Specific backup version timestamp (defaults to latest)
        #[arg(long)]
        version: Option<String>,
        /// Optional passphrase if the backup is encrypted on cloud
        #[arg(long, env = "SAVE_MANAGER_PASSPHRASE", hide_env_values = true)]
        passphrase: Option<String>,
    },
    /// Manage cloud vault configuration and cross-machine synchronization
    Vault {
        #[command(subcommand)]
        action: VaultCommands,
    },
    /// Configure 0MB RAM periodic backups using systemd user timers
    Schedule {
        #[command(subcommand)]
        action: ScheduleCommands,
    },
}

#[derive(Debug, Args)]
struct BackupArgs {
    /// Game ID or name (omit when using --all)
    game: Option<String>,
    /// Back up all linked games
    #[arg(long)]
    all: bool,
    /// Push backups to the configured cloud vault after local backup
    #[arg(long)]
    sync: bool,
    /// Optional passphrase for cloud encryption
    #[arg(long, env = "SAVE_MANAGER_PASSPHRASE", hide_env_values = true)]
    passphrase: Option<String>,
}

#[derive(Debug, Subcommand)]
enum VaultCommands {
    /// Configure the cloud storage backend and vault settings
    Config {
        #[command(subcommand)]
        provider: VaultProviderCommands,
    },
    /// Discover vaults available on the configured cloud backend
    List,
    /// Test connectivity and write permissions on the configured cloud backend
    Test,
    /// Pull a vault manifest from cloud onto this machine (new games start unlinked)
    Pull {
        /// Vault name on cloud (defaults to configured vault_name)
        #[arg(long)]
        vault: Option<String>,
    },
    /// Push local backups to the configured cloud vault (merges existing cloud manifest)
    Push {
        /// Optionally push only a single game (by ID or name)
        game: Option<String>,
        /// Optional passphrase for cloud encryption
        #[arg(long, env = "SAVE_MANAGER_PASSPHRASE", hide_env_values = true)]
        passphrase: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum VaultProviderCommands {
    /// Configure an S3-compatible backend (Cloudflare R2, Backblaze B2, MinIO)
    S3 {
        #[arg(long, default_value = "default")]
        vault_name: String,
        #[arg(long)]
        endpoint: String,
        #[arg(long, default_value = "auto")]
        region: String,
        #[arg(long)]
        bucket: String,
        #[arg(long)]
        access_key: String,
        #[arg(long)]
        secret_key: String,
        #[arg(long)]
        root_path: Option<String>,
        /// Enable AES-256-GCM + Argon2id encryption before upload
        #[arg(long)]
        encrypt: bool,
        /// Optional passphrase saved in 0600 config.json for unattended scheduled sync
        #[arg(long)]
        passphrase: Option<String>,
    },
    /// Configure a WebDAV backend (Koofr, Nextcloud, InfiniCLOUD)
    Webdav {
        #[arg(long, default_value = "default")]
        vault_name: String,
        #[arg(long)]
        endpoint: String,
        #[arg(long)]
        username: String,
        #[arg(long)]
        password: String,
        #[arg(long)]
        root_path: Option<String>,
        /// Enable AES-256-GCM + Argon2id encryption before upload
        #[arg(long)]
        encrypt: bool,
        /// Optional passphrase saved in 0600 config.json for unattended scheduled sync
        #[arg(long)]
        passphrase: Option<String>,
    },
    /// Configure a GitHub Private Repository backend
    Github {
        #[arg(long, default_value = "default")]
        vault_name: String,
        #[arg(long)]
        token: String,
        #[arg(long)]
        owner: String,
        #[arg(long)]
        repo: String,
        #[arg(long, default_value = "main")]
        branch: String,
        /// Enable AES-256-GCM + Argon2id encryption before upload
        #[arg(long)]
        encrypt: bool,
        /// Optional passphrase saved in 0600 config.json for unattended scheduled sync
        #[arg(long)]
        passphrase: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ScheduleCommands {
    /// Install and enable a periodic systemd user timer (every <hours> hours)
    Set {
        /// Backup interval in hours (>= 1)
        hours: u32,
    },
    /// Disable and stop the periodic systemd user timer
    Disable,
    /// Display current systemd user timer configuration and status
    Status,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    let manager = SaveManager::from_env()?;

    match cli.command {
        Commands::Add {
            name,
            path,
            ignore_patterns,
            max_backups,
        } => {
            let entry = manager.add_game(&name, &path, ignore_patterns, max_backups)?;
            println!(
                "Added game '{}' (id: {}, type: {}, max_backups: {}) -> {}",
                entry.name,
                entry.id,
                if entry.is_dir { "directory" } else { "file" },
                entry.max_backups,
                entry
                    .local_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<unlinked>".to_string())
            );
        }

        Commands::Remove {
            game,
            delete_backups,
        } => {
            let removed = manager.remove_game(&game, delete_backups)?;
            println!(
                "Removed game '{}' (id: {}){}",
                removed.name,
                removed.id,
                if delete_backups {
                    " and deleted local backups"
                } else {
                    ""
                }
            );
        }

        Commands::List => {
            let summaries = manager.list_games()?;
            if summaries.is_empty() {
                println!("No games tracked yet. Use `save-manager-cli add <name> <path>` or `vault pull`.");
                return Ok(());
            }
            println!(
                "{:<20} {:<24} {:<10} {:<8} {:<22} LOCAL PATH",
                "ID", "NAME", "STATUS", "BACKUPS", "LAST BACKUP"
            );
            for s in summaries {
                let last_backup = s
                    .entry
                    .last_backup_at
                    .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
                    .unwrap_or_else(|| "-".to_string());
                let path_display = s
                    .entry
                    .local_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "<unlinked>".to_string());
                println!(
                    "{:<20} {:<24} {:<10} {:<8} {:<22} {}",
                    s.entry.id,
                    s.entry.name,
                    s.entry.status(),
                    s.local_backups.len(),
                    last_backup,
                    path_display
                );
            }
        }

        Commands::Link { game, new_path } => {
            let updated = manager.link_game(&game, &new_path)?;
            println!(
                "Linked game '{}' (id: {}) -> {}",
                updated.name,
                updated.id,
                updated
                    .local_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            );
        }

        Commands::Backup(args) => {
            if !args.all && args.game.is_none() {
                return Err(SaveManagerError::Config(
                    "Specify a <game> or pass --all".to_string(),
                ));
            }
            if args.all && args.game.is_some() {
                return Err(SaveManagerError::Config(
                    "Cannot specify both <game> and --all".to_string(),
                ));
            }

            let outcomes = if args.all {
                manager.backup_all()?
            } else {
                vec![manager.backup_game(args.game.as_deref().unwrap())?]
            };

            for outcome in &outcomes {
                print_backup_outcome(outcome);
            }

            if args.sync {
                let cfg = manager.load_config()?;
                if cfg.vault.is_none() {
                    println!("No cloud vault configured; skipping cloud sync.");
                } else {
                    let game_filter = if args.all { None } else { args.game.as_deref() };
                    let report = manager
                        .push_configured_vault(game_filter, args.passphrase.as_deref())
                        .await?;
                    println!(
                        "Synced vault '{}': {} game(s), {} uploaded, {} old cloud backup(s) pruned.",
                        report.vault_name,
                        report.games_synced,
                        report.uploaded_backups,
                        report.pruned_remote_backups
                    );
                }
            }
        }

        Commands::Restore {
            game,
            version,
            passphrase,
        } => {
            let outcome = manager
                .restore_game(&game, version.as_deref(), passphrase.as_deref())
                .await?;
            println!(
                "Restored '{}' version {} -> {}{}",
                outcome.game_id,
                outcome.restored_version,
                outcome.target_path.display(),
                if outcome.downloaded_from_cloud {
                    " (downloaded from cloud)"
                } else {
                    ""
                }
            );
            if let Some(snap) = outcome.safety_snapshot {
                println!("Safety snapshot saved at: {}", snap.display());
            }
        }

        Commands::Vault { action } => match action {
            VaultCommands::Config { provider } => {
                let vault_cfg = match provider {
                    VaultProviderCommands::S3 {
                        vault_name,
                        endpoint,
                        region,
                        bucket,
                        access_key,
                        secret_key,
                        root_path,
                        encrypt,
                        passphrase,
                    } => VaultConfig {
                        vault_name,
                        backend: CloudBackendConfig::S3 {
                            endpoint,
                            region,
                            bucket,
                            access_key,
                            secret_key,
                            root_path,
                        },
                        encryption: EncryptionConfig {
                            enabled: encrypt || passphrase.is_some(),
                            passphrase,
                        },
                    },
                    VaultProviderCommands::Webdav {
                        vault_name,
                        endpoint,
                        username,
                        password,
                        root_path,
                        encrypt,
                        passphrase,
                    } => VaultConfig {
                        vault_name,
                        backend: CloudBackendConfig::WebDav {
                            endpoint,
                            username,
                            password,
                            root_path,
                        },
                        encryption: EncryptionConfig {
                            enabled: encrypt || passphrase.is_some(),
                            passphrase,
                        },
                    },
                    VaultProviderCommands::Github {
                        vault_name,
                        token,
                        owner,
                        repo,
                        branch,
                        encrypt,
                        passphrase,
                    } => VaultConfig {
                        vault_name,
                        backend: CloudBackendConfig::GitHub {
                            token,
                            owner,
                            repo,
                            branch,
                        },
                        encryption: EncryptionConfig {
                            enabled: encrypt || passphrase.is_some(),
                            passphrase,
                        },
                    },
                };
                let name = vault_cfg.vault_name.clone();
                let enc = vault_cfg.encryption.enabled;
                manager.set_vault_config(vault_cfg)?;
                println!(
                    "Saved cloud vault configuration for '{}' (encryption: {}, config permissions: 0600).",
                    name,
                    if enc { "enabled" } else { "disabled" }
                );
            }

            VaultCommands::List => {
                let vaults = manager.list_configured_vaults().await?;
                if vaults.is_empty() {
                    println!("No vaults found on the configured cloud backend.");
                } else {
                    println!("Discovered cloud vaults:");
                    for v in vaults {
                        println!("  - {v}");
                    }
                }
            }

            VaultCommands::Test => {
                manager.test_configured_vault().await?;
                println!("Cloud storage connection test succeeded.");
            }

            VaultCommands::Pull { vault } => {
                let report = manager.pull_configured_vault(vault.as_deref()).await?;
                println!(
                    "Pulled vault '{}' ({} total games: {} newly added as unlinked, {} already present).",
                    report.vault_name,
                    report.total_games_in_vault,
                    report.newly_added_unlinked.len(),
                    report.already_present.len()
                );
                if !report.newly_added_unlinked.is_empty() {
                    println!("Newly added unlinked games (run `link <game> <new_path>` then `restore <game>`):");
                    for id in &report.newly_added_unlinked {
                        println!("  - {id}");
                    }
                }
            }

            VaultCommands::Push { game, passphrase } => {
                let report = manager
                    .push_configured_vault(game.as_deref(), passphrase.as_deref())
                    .await?;
                println!(
                    "Pushed vault '{}': {} game(s), {} backup(s) uploaded, {} old remote backup(s) pruned.",
                    report.vault_name,
                    report.games_synced,
                    report.uploaded_backups,
                    report.pruned_remote_backups
                );
            }
        },

        Commands::Schedule { action } => match action {
            ScheduleCommands::Set { hours } => {
                let units = scheduler::set_schedule(manager.paths(), hours)?;
                println!(
                    "Scheduled automatic backup every {hours}h.\n  Service: {}\n  Timer:   {}\n  Binary:  {}",
                    units.service_path.display(),
                    units.timer_path.display(),
                    units.exec_binary.display()
                );
            }
            ScheduleCommands::Disable => {
                scheduler::disable_schedule()?;
                println!("Disabled and stopped save-manager.timer.");
            }
            ScheduleCommands::Status => {
                let status = scheduler::schedule_status(manager.paths())?;
                println!(
                    "Schedule installed: {}\nInterval:           {}\nSystemd enabled:    {}\nSystemd active:     {}\nService unit:       {}\nTimer unit:         {}",
                    status.units_installed,
                    status
                        .interval_hours
                        .map(|h| format!("every {h}h"))
                        .unwrap_or_else(|| "-".to_string()),
                    status.systemd_enabled,
                    status.systemd_active,
                    status.service_path.display(),
                    status.timer_path.display()
                );
            }
        },
    }

    Ok(())
}

fn print_backup_outcome(outcome: &BackupOutcome) {
    match outcome {
        BackupOutcome::Created {
            game_id,
            version,
            pruned_local,
            ..
        } => {
            println!(
                "[OK]   {game_id}: created backup {} ({} bytes, blake3: {}..){}",
                version.timestamp,
                version.size_bytes,
                &version.hash[..12.min(version.hash.len())],
                if *pruned_local > 0 {
                    format!(", pruned {pruned_local} old local backup(s)")
                } else {
                    String::new()
                }
            );
        }
        BackupOutcome::SkippedUnchanged { game_id, hash } => {
            println!(
                "[SKIP] {game_id}: unchanged (blake3: {}..)",
                &hash[..12.min(hash.len())]
            );
        }
        BackupOutcome::SkippedUnlinked { game_id } => {
            println!("[SKIP] {game_id}: unlinked (run `link <game> <new_path>` first)");
        }
    }
}
