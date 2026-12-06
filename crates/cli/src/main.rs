use std::io::BufRead;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use meosave_manager_core::{
    BackupOutcome, CloudBackendConfig, EncryptionConfig, GitHubStorage, Result, SaveManager,
    SaveManagerError, TokenApplyMode, TokenExportOptions, VaultConfig, github_auth, scheduler,
    setup_token,
};

const SENSITIVE_CHILD_ENV_VARS: &[&str] = &[
    "MEOSAVE_PASSPHRASE",
    "SAVE_MANAGER_PASSPHRASE",
    "MEOSAVE_TOKEN_PASSPHRASE",
    "SAVE_MANAGER_TOKEN_PASSPHRASE",
    "MEOSAVE_S3_SECRET_KEY",
    "MEOSAVE_WEBDAV_PASSWORD",
    "MEOSAVE_GITHUB_TOKEN",
];

#[derive(Debug, Parser)]
#[command(
    name = "meosave-manager-cli",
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
    /// Remove a tracked game from meosave-manager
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
        #[arg(long, env = "MEOSAVE_PASSPHRASE", hide_env_values = true)]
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
    /// Export, inspect, or import a portable Setup Token for fast new-machine onboarding
    Token {
        #[command(subcommand)]
        action: TokenCommands,
    },
    /// Launch a game command (e.g. Steam `%command%`) and automatically back up when it exits
    Run {
        /// Game ID or name
        game: String,
        /// Command and arguments to run (place after `--`)
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
    /// Watch running games with `backup_on_exit` enabled and back them up automatically on exit
    Watch {
        /// Polling interval in seconds
        #[arg(long, default_value_t = 5)]
        interval_secs: u64,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CliApplyMode {
    Merge,
    Overwrite,
}

#[derive(Debug, Subcommand)]
enum TokenCommands {
    /// Generate a compact portable Setup Token (SMCFG1E.* encrypted by default)
    Export {
        /// Exclude cloud vault credentials from the token
        #[arg(long)]
        no_vault: bool,
        /// Exclude vault encryption passphrase from the token
        #[arg(long)]
        no_vault_passphrase: bool,
        /// Exclude application settings from the token
        #[arg(long)]
        no_settings: bool,
        /// Include game list metadata (exported as unlinked, without local paths)
        #[arg(long)]
        include_games: bool,
        /// Master passphrase to encrypt the token (recommended; pass '-' to read from stdin)
        #[arg(long, env = "MEOSAVE_TOKEN_PASSPHRASE", hide_env_values = true)]
        master_passphrase: Option<String>,
        /// Export without encryption (WARNING: credentials will be readable by anyone with the token)
        #[arg(long)]
        unencrypted: bool,
    },
    /// Decode and preview what a Setup Token contains without modifying local config
    Inspect {
        /// The SMCFG1E.* or SMCFG1P.* token string (pass '-' to read from stdin)
        token: String,
        /// Master passphrase (required for SMCFG1E.* tokens)
        #[arg(long, env = "MEOSAVE_TOKEN_PASSPHRASE", hide_env_values = true)]
        master_passphrase: Option<String>,
    },
    /// Import a Setup Token into ~/.config/meosave-manager/config.json (0600)
    Import {
        /// The SMCFG1E.* or SMCFG1P.* token string (pass '-' to read from stdin)
        token: String,
        /// Master passphrase (required for SMCFG1E.* tokens)
        #[arg(long, env = "MEOSAVE_TOKEN_PASSPHRASE", hide_env_values = true)]
        master_passphrase: Option<String>,
        /// How to apply imported game entries (merge keeps existing linked games)
        #[arg(long, value_enum, default_value_t = CliApplyMode::Merge)]
        mode: CliApplyMode,
    },
}

#[derive(Debug, Args)]
struct BackupArgs {
    /// Game ID or name (omit when using --all or --scheduled)
    game: Option<String>,
    /// Back up all linked games
    #[arg(long)]
    all: bool,
    /// Back up only games due by their per-game or global schedule (used by systemd timer)
    #[arg(long)]
    scheduled: bool,
    /// Push backups to the configured cloud vault after local backup
    #[arg(long)]
    sync: bool,
    /// Optional passphrase for cloud encryption
    #[arg(long, env = "MEOSAVE_PASSPHRASE", hide_env_values = true)]
    passphrase: Option<String>,
}

#[derive(Debug, Subcommand)]
enum VaultCommands {
    /// Sign in to GitHub using 1-click OAuth Device Flow (auto-creates private repo)
    LoginGithub {
        /// GitHub OAuth App Client ID (defaults to built-in meosave-manager OAuth App)
        #[arg(long, env = "MEOSAVE_GITHUB_CLIENT_ID")]
        client_id: Option<String>,
        /// Private repository name to create or reuse
        #[arg(long, default_value = "meosave-manager-vault")]
        repo: String,
        /// Vault name stored inside the repository
        #[arg(long, default_value = "default")]
        vault_name: String,
    },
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
        #[arg(long, env = "MEOSAVE_PASSPHRASE", hide_env_values = true)]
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
        /// S3 secret access key (prefer env MEOSAVE_S3_SECRET_KEY or pass '-' to read from stdin)
        #[arg(long, env = "MEOSAVE_S3_SECRET_KEY", hide_env_values = true)]
        secret_key: String,
        #[arg(long)]
        root_path: Option<String>,
        /// Enable AES-256-GCM + Argon2id encryption before upload
        #[arg(long)]
        encrypt: bool,
        /// Optional passphrase saved in 0600 config.json for unattended scheduled sync (or MEOSAVE_PASSPHRASE)
        #[arg(long, env = "MEOSAVE_PASSPHRASE", hide_env_values = true)]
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
        /// WebDAV app password (prefer env MEOSAVE_WEBDAV_PASSWORD or pass '-' to read from stdin)
        #[arg(long, env = "MEOSAVE_WEBDAV_PASSWORD", hide_env_values = true)]
        password: String,
        #[arg(long)]
        root_path: Option<String>,
        /// Enable AES-256-GCM + Argon2id encryption before upload
        #[arg(long)]
        encrypt: bool,
        /// Optional passphrase saved in 0600 config.json for unattended scheduled sync (or MEOSAVE_PASSPHRASE)
        #[arg(long, env = "MEOSAVE_PASSPHRASE", hide_env_values = true)]
        passphrase: Option<String>,
    },
    /// Configure a GitHub Private Repository backend
    Github {
        #[arg(long, default_value = "default")]
        vault_name: String,
        /// GitHub PAT (prefer env MEOSAVE_GITHUB_TOKEN or pass '-' to read from stdin)
        #[arg(long, env = "MEOSAVE_GITHUB_TOKEN", hide_env_values = true)]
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
        /// Optional passphrase saved in 0600 config.json for unattended scheduled sync (or MEOSAVE_PASSPHRASE)
        #[arg(long, env = "MEOSAVE_PASSPHRASE", hide_env_values = true)]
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
        Ok(code) => code,
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn resolve_secret_arg(val: String) -> Result<String> {
    if val == "-" {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    } else {
        Ok(val)
    }
}

fn resolve_optional_secret(val: Option<String>, legacy_env: &str) -> Result<Option<String>> {
    match val {
        Some(v) => Ok(Some(resolve_secret_arg(v)?)),
        None => Ok(std::env::var(legacy_env).ok().filter(|s| !s.is_empty())),
    }
}

async fn run(cli: Cli) -> Result<ExitCode> {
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
                println!(
                    "No games tracked yet. Use `meosave-manager-cli add <name> <path>` or `vault pull`."
                );
                return Ok(ExitCode::SUCCESS);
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
            let passphrase = resolve_optional_secret(args.passphrase, "SAVE_MANAGER_PASSPHRASE")?;
            if args.scheduled {
                if args.all || args.game.is_some() {
                    return Err(SaveManagerError::Config(
                        "Cannot combine --scheduled with <game> or --all".to_string(),
                    ));
                }
                let results = manager.backup_scheduled()?;
                let cfg = manager.load_config()?;
                let mut had_error = false;
                for (outcome, should_sync) in &results {
                    print_backup_outcome(outcome);
                    if matches!(outcome, BackupOutcome::Failed { .. }) {
                        had_error = true;
                        continue;
                    }
                    // Only sync to cloud when a new local backup was actually created.
                    if let BackupOutcome::Created { game_id, .. } = outcome
                        && *should_sync
                        && cfg.vault.is_some()
                    {
                        match manager
                            .push_configured_vault(Some(game_id), passphrase.as_deref())
                            .await
                        {
                            Ok(report) => {
                                if report.uploaded_backups > 0 || report.pruned_remote_backups > 0 {
                                    println!(
                                        "Synced '{}' -> vault '{}': {} uploaded, {} pruned.",
                                        game_id,
                                        report.vault_name,
                                        report.uploaded_backups,
                                        report.pruned_remote_backups
                                    );
                                }
                            }
                            Err(e) => {
                                eprintln!("[ERR]  {game_id}: cloud sync failed: {e}");
                                had_error = true;
                            }
                        }
                    }
                }
                return Ok(if had_error {
                    ExitCode::FAILURE
                } else {
                    ExitCode::SUCCESS
                });
            }

            let outcomes = match (args.all, args.game.as_deref()) {
                (true, Some(_)) => {
                    return Err(SaveManagerError::Config(
                        "Cannot specify both <game> and --all".to_string(),
                    ));
                }
                (false, None) => {
                    return Err(SaveManagerError::Config(
                        "Specify a <game> or pass --all".to_string(),
                    ));
                }
                (true, None) => manager.backup_all()?,
                (false, Some(game)) => vec![manager.backup_game(game)?],
            };

            let mut had_error = false;
            for outcome in &outcomes {
                print_backup_outcome(outcome);
                if matches!(outcome, BackupOutcome::Failed { .. }) {
                    had_error = true;
                }
            }

            if args.sync {
                let cfg = manager.load_config()?;
                if cfg.vault.is_none() {
                    println!("No cloud vault configured; skipping cloud sync.");
                } else {
                    let game_filter = if args.all { None } else { args.game.as_deref() };
                    let report = manager
                        .push_configured_vault(game_filter, passphrase.as_deref())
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

            if had_error {
                return Ok(ExitCode::FAILURE);
            }
        }

        Commands::Restore {
            game,
            version,
            passphrase,
        } => {
            let passphrase = resolve_optional_secret(passphrase, "SAVE_MANAGER_PASSPHRASE")?;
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
            VaultCommands::LoginGithub {
                client_id,
                repo,
                vault_name,
            } => {
                let cfg = manager.load_config()?;
                let resolved_id = github_auth::resolve_client_id(
                    client_id
                        .as_deref()
                        .or(cfg.settings.github_oauth_client_id.as_deref()),
                )
                .ok_or_else(|| {
                    SaveManagerError::Config(
                        "Missing GitHub OAuth Client ID. Pass --client-id <ID> or set MEOSAVE_GITHUB_CLIENT_ID."
                            .to_string(),
                    )
                })?;

                let challenge = github_auth::request_device_code(&resolved_id).await?;
                println!(
                    "Open this URL in your browser: {}",
                    challenge.verification_uri
                );
                println!("Enter code: {}", challenge.user_code);
                println!("Waiting for GitHub authorization...");

                let auth =
                    github_auth::poll_and_provision_vault(&resolved_id, &challenge, Some(&repo))
                        .await?;

                let vault_cfg = VaultConfig {
                    vault_name: vault_name.clone(),
                    backend: CloudBackendConfig::GitHub {
                        token: auth.token,
                        owner: auth.owner.clone(),
                        repo: auth.repo.clone(),
                        branch: auth.branch,
                    },
                    encryption: EncryptionConfig::default(),
                };
                manager.set_vault_config(vault_cfg)?;
                println!(
                    "Connected to GitHub: {}/{} (vault: '{}'{}).",
                    auth.owner,
                    auth.repo,
                    vault_name,
                    if auth.repo_created {
                        ", created new private repo"
                    } else {
                        ", reused existing repo"
                    }
                );
            }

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
                    } => {
                        let secret_key = resolve_secret_arg(secret_key)?;
                        let passphrase = passphrase.map(resolve_secret_arg).transpose()?;
                        VaultConfig {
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
                        }
                    }
                    VaultProviderCommands::Webdav {
                        vault_name,
                        endpoint,
                        username,
                        password,
                        root_path,
                        encrypt,
                        passphrase,
                    } => {
                        let password = resolve_secret_arg(password)?;
                        let passphrase = passphrase.map(resolve_secret_arg).transpose()?;
                        VaultConfig {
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
                        }
                    }
                    VaultProviderCommands::Github {
                        vault_name,
                        token,
                        owner,
                        repo,
                        branch,
                        encrypt,
                        passphrase,
                    } => {
                        let token = resolve_secret_arg(token)?;
                        let passphrase = passphrase.map(resolve_secret_arg).transpose()?;
                        VaultConfig {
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
                        }
                    }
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
                if let Some(v) = manager.load_config()?.vault
                    && let CloudBackendConfig::GitHub {
                        token,
                        owner,
                        repo,
                        branch,
                    } = v.backend
                    && let Ok(gh) = GitHubStorage::new(token, owner, repo, branch)
                    && let Ok(quota) = gh.fetch_repo_quota().await
                {
                    println!(
                        "GitHub storage ({}): {:.1} MB used / {:.0} MB (~{:.1} MB remaining).",
                        quota.repo_full_name,
                        quota.used_mb(),
                        quota.limit_mb(),
                        quota.remaining_mb()
                    );
                }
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
                    println!(
                        "Newly added unlinked games (run `link <game> <new_path>` then `restore <game>`):"
                    );
                    for id in &report.newly_added_unlinked {
                        println!("  - {id}");
                    }
                }
            }

            VaultCommands::Push { game, passphrase } => {
                let passphrase = resolve_optional_secret(passphrase, "SAVE_MANAGER_PASSPHRASE")?;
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
                println!("Disabled and stopped meosave-manager.timer.");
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

        Commands::Token { action } => match action {
            TokenCommands::Export {
                no_vault,
                no_vault_passphrase,
                no_settings,
                include_games,
                master_passphrase,
                unencrypted,
            } => {
                let master_passphrase =
                    resolve_optional_secret(master_passphrase, "SAVE_MANAGER_TOKEN_PASSPHRASE")?;
                if !unencrypted && master_passphrase.as_deref().is_none_or(str::is_empty) {
                    return Err(SaveManagerError::Crypto(
                        "Provide --master-passphrase (or MEOSAVE_TOKEN_PASSPHRASE), or explicitly pass --unencrypted"
                            .to_string(),
                    ));
                }
                if unencrypted {
                    eprintln!(
                        "WARNING: Exporting an unencrypted setup token (SMCFG1P.*). Store it only in a trusted password manager."
                    );
                }
                let cfg = manager.load_config()?;
                let opts = TokenExportOptions {
                    include_vault: !no_vault,
                    include_vault_passphrase: !no_vault_passphrase,
                    include_settings: !no_settings,
                    include_games,
                };
                let pass = if unencrypted {
                    None
                } else {
                    master_passphrase.as_deref()
                };
                let token = setup_token::export_setup_token(&cfg, &opts, pass)?;
                println!("{token}");
            }
            TokenCommands::Inspect {
                token,
                master_passphrase,
            } => {
                let token = resolve_secret_arg(token)?;
                let master_passphrase =
                    resolve_optional_secret(master_passphrase, "SAVE_MANAGER_TOKEN_PASSPHRASE")?;
                let (_, preview) =
                    setup_token::decode_setup_token(&token, master_passphrase.as_deref())?;
                println!(
                    "Setup Token v{} ({})",
                    preview.version,
                    if preview.encrypted {
                        "encrypted"
                    } else {
                        "unencrypted"
                    }
                );
                println!(
                    "  Cloud Vault:      {}",
                    preview.vault_summary.as_deref().unwrap_or("none")
                );
                println!("  Vault Passphrase: {}", preview.has_vault_passphrase);
                println!("  App Settings:     {}", preview.has_settings);
                println!("  Games metadata:   {}", preview.game_count);
                if !preview.game_names.is_empty() {
                    println!("    -> {}", preview.game_names.join(", "));
                }
            }
            TokenCommands::Import {
                token,
                master_passphrase,
                mode,
            } => {
                let token = resolve_secret_arg(token)?;
                let master_passphrase =
                    resolve_optional_secret(master_passphrase, "SAVE_MANAGER_TOKEN_PASSPHRASE")?;
                let (payload, preview) =
                    setup_token::decode_setup_token(&token, master_passphrase.as_deref())?;
                let apply_mode = match mode {
                    CliApplyMode::Merge => TokenApplyMode::Merge,
                    CliApplyMode::Overwrite => TokenApplyMode::Overwrite,
                };
                let report = setup_token::apply_setup_token(manager.paths(), &payload, apply_mode)?;
                println!(
                    "Imported Setup Token v{} (vault: {}, settings: {}, +{} games added, {} games updated).",
                    preview.version,
                    report.applied_vault,
                    report.applied_settings,
                    report.added_games,
                    report.updated_games
                );
            }
        },

        Commands::Run { game, command } => {
            let (prog, args) = command
                .split_first()
                .ok_or_else(|| SaveManagerError::Config("No command provided".to_string()))?;
            let mut cmd = tokio::process::Command::new(prog);
            cmd.args(args);
            for key in SENSITIVE_CHILD_ENV_VARS {
                cmd.env_remove(key);
            }
            let status = cmd.status().await?;

            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let outcome = manager.backup_game(&game)?;
            print_backup_outcome(&outcome);

            let cfg = manager.load_config()?;
            let should_sync = cfg
                .games
                .iter()
                .find(|g| {
                    g.id == game
                        || meosave_manager_core::config::normalize_unicode_key(&g.name)
                            == meosave_manager_core::config::normalize_unicode_key(&game)
                })
                .map(|g| g.effective_auto_sync(cfg.settings.auto_sync_on_manual_backup))
                .unwrap_or(cfg.settings.auto_sync_on_manual_backup);
            if should_sync && cfg.vault.is_some() {
                let report = manager.push_configured_vault(Some(&game), None).await?;
                println!(
                    "Synced '{}' -> vault '{}': {} uploaded, {} pruned.",
                    game, report.vault_name, report.uploaded_backups, report.pruned_remote_backups
                );
            }
            if let Some(code) = status.code() {
                return Ok(ExitCode::from(code as u8));
            }
            return Ok(ExitCode::FAILURE);
        }

        Commands::Watch { interval_secs } => {
            let interval = std::time::Duration::from_secs(interval_secs.max(2));
            let mut prev_running = std::collections::HashSet::<String>::new();
            println!(
                "Watching games with backup_on_exit enabled (poll every {}s). Press Ctrl+C to stop.",
                interval.as_secs()
            );

            #[cfg(unix)]
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

            loop {
                let cfg = manager.load_config()?;
                let games_for_scan = cfg.games.clone();
                let current = tokio::task::spawn_blocking(move || {
                    meosave_manager_core::process_watch::detect_running_games(&games_for_scan)
                })
                .await
                .map_err(|e| SaveManagerError::Config(format!("Watcher task failed: {e}")))?;

                let exited: Vec<String> = prev_running
                    .iter()
                    .filter(|id| !current.contains(*id))
                    .cloned()
                    .collect();
                prev_running = current;

                if !exited.is_empty() {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    for gid in exited {
                        let mgr_clone = manager.clone();
                        let gid_clone = gid.clone();
                        let backup_res =
                            tokio::task::spawn_blocking(move || mgr_clone.backup_game(&gid_clone))
                                .await;
                        match backup_res {
                            Ok(Ok(outcome)) => {
                                print_backup_outcome(&outcome);
                                if matches!(outcome, BackupOutcome::Created { .. }) {
                                    let should_sync = cfg
                                        .games
                                        .iter()
                                        .find(|g| g.id == gid)
                                        .map(|g| {
                                            g.effective_auto_sync(
                                                cfg.settings.auto_sync_on_manual_backup,
                                            )
                                        })
                                        .unwrap_or(cfg.settings.auto_sync_on_manual_backup);
                                    if should_sync && cfg.vault.is_some() {
                                        match manager.push_configured_vault(Some(&gid), None).await
                                        {
                                            Ok(report) => println!(
                                                "Auto-synced '{gid}': {} uploaded, {} pruned.",
                                                report.uploaded_backups,
                                                report.pruned_remote_backups
                                            ),
                                            Err(e) => {
                                                eprintln!("[ERR]  {gid}: auto-sync failed: {e}")
                                            }
                                        }
                                    }
                                }
                            }
                            Ok(Err(e)) => eprintln!("[ERR]  {gid}: backup on exit failed: {e}"),
                            Err(e) => eprintln!("[ERR]  {gid}: watcher worker failed: {e}"),
                        }
                    }
                }

                #[cfg(unix)]
                tokio::select! {
                    _ = tokio::time::sleep(interval) => {}
                    _ = tokio::signal::ctrl_c() => {
                        println!("Stopping watcher gracefully (SIGINT).");
                        break;
                    }
                    _ = sigterm.recv() => {
                        println!("Stopping watcher gracefully (SIGTERM).");
                        break;
                    }
                }
                #[cfg(not(unix))]
                tokio::select! {
                    _ = tokio::time::sleep(interval) => {}
                    _ = tokio::signal::ctrl_c() => {
                        println!("Stopping watcher gracefully (SIGINT).");
                        break;
                    }
                }
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}

fn short_hash(hash: &str) -> String {
    hash.chars().take(12).collect()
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
                short_hash(&version.hash),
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
                short_hash(hash)
            );
        }
        BackupOutcome::SkippedUnlinked { game_id } => {
            println!("[SKIP] {game_id}: unlinked (run `link <game> <new_path>` first)");
        }
        BackupOutcome::Failed { game_id, error } => {
            eprintln!("[ERR]  {game_id}: backup failed: {error}");
        }
    }
}
