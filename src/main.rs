mod cli;
mod collector;
mod config;
mod daemon;
mod embedding;
mod engine;
mod hub;
mod mcp;
mod personal;
mod prompts;
mod protocol;
mod quality;
mod storage;
mod wiki;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "amem", version, about = "Local-first cross-agent duplex memory system")]
struct Cli {
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the personal memory workspace and local web UI
    Up {
        /// Override the loopback web port for this run
        #[arg(long)]
        port: Option<u16>,
    },
    /// Open the local workspace in your browser, starting it when needed
    Open {
        /// Override the configured loopback web port
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
    },
    /// Preview or merge archived session evidence into an existing local database
    MergeArchive {
        #[arg(long)]
        archive: PathBuf,
        #[arg(long)]
        target: PathBuf,
        #[arg(long)]
        apply: bool,
    },
    /// Run the isolated multi-user Hub behind an HTTPS reverse proxy
    Hub {
        #[arg(long, default_value = "127.0.0.1:47320")]
        bind: SocketAddr,
        #[arg(long)]
        data: Option<PathBuf>,
        #[arg(long)]
        ui: Option<PathBuf>,
    },
    /// Run the local daemon with background Hub synchronization
    Edge {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Pair this machine or show the current Hub binding
    Machine {
        #[command(subcommand)]
        action: MachineAction,
    },
    /// Manage the local memory daemon
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Show daemon health and duplex memory graph statistics
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Run a local environment, daemon, model, and collector self-check
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Evaluate recall against a local golden-query suite
    Eval {
        #[arg(long, default_value = "eval/golden_queries.yaml")]
        fixtures: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Duplex spreading-activation recall (hippocampus + neocortex wiki + peer sessions)
    Recall {
        query: String,
        #[arg(short, long)]
        keywords: Option<String>,
        #[arg(long, default_value = "cli")]
        agent: String,
        #[arg(long)]
        session: Option<String>,
        #[arg(long, default_value_t = 6)]
        top_k: usize,
        #[arg(long)]
        json: bool,
    },
    /// Explicitly store a high-value memory entry
    Remember {
        content: String,
        #[arg(long)]
        context: Option<String>,
        #[arg(long)]
        gotcha: Option<String>,
        #[arg(short, long)]
        keywords: Option<String>,
        #[arg(long, default_value = "project")]
        scope: String,
        #[arg(long, default_value = "code")]
        domain: String,
        #[arg(long, default_value = "knowledge")]
        mem_type: String,
        #[arg(long, default_value = "cli")]
        agent: String,
        #[arg(long)]
        session: Option<String>,
        #[arg(long, default_value_t = 0.7)]
        importance: f32,
        #[arg(long)]
        json: bool,
    },
    /// Hebbian positive/negative reinforcement for a memory or wiki node
    Reinforce {
        target_id: String,
        #[arg(long, default_value = "memory")]
        target_type: String,
        #[arg(long, default_value = "positive")]
        signal: String,
        #[arg(long, default_value = "cli")]
        agent: String,
    },
    /// Inspect local multi-agent sessions and cross-session digests
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    /// Browse and progressively read local LLM Wiki pages
    Wiki {
        #[command(subcommand)]
        action: WikiAction,
    },
    /// Trigger background auto-compaction, ACT-R decay, and LLM Wiki distillation
    Consolidate {
        #[arg(long, default_value_t = true)]
        compact: bool,
        #[arg(long)]
        distill: bool,
    },
    /// Run thin stateless MCP Server over stdio
    Mcp {
        /// Override the port of the running local Amem daemon
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
    },
    /// Connect local Amem MCP to one Agent or all detected supported Agents
    InstallMcp {
        #[arg(value_enum)]
        agent: cli::mcp_install::Agent,
        /// Report the file and planned action without writing
        #[arg(long)]
        dry_run: bool,
        /// Use a specific local Amem library
        #[arg(long)]
        data_dir: Option<PathBuf>,
        /// Connect to a daemon started with a custom port
        #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
    },
    /// Run native bidirectional lifecycle hook over stdin/stdout (claude-code, codex, cursor)
    Hook {
        /// Target harness name: claude-code, codex, or cursor
        agent: String,
    },
    /// Install native bidirectional hooks into a local harness config (claude-code, codex, cursor)
    Install {
        /// Target harness name: claude-code, codex, or cursor
        agent: String,
        /// Preview the merged hook config without writing to disk
        #[arg(long)]
        dry_run: bool,
    },
    /// Build the local historical memory and LLM Wiki
    History {
        #[command(subcommand)]
        action: HistoryAction,
    },
    /// Manage local AMEM data storage location and migration
    Data {
        #[command(subcommand)]
        action: DataAction,
    },
}

#[derive(Subcommand)]
enum HistoryAction {
    /// Import normalized JSONL session records from a file or stdin
    Import {
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Merge full-text index segments and make obsolete pages available for reuse
    Optimize,
    /// Preview or quarantine structurally verified passive log noise
    Clean {
        #[arg(long)]
        apply: bool,
    },
    /// Generate sourced Wiki pages for imported memory
    Wiki {
        #[arg(long, default_value_t = 4)]
        jobs: usize,
        #[arg(long)]
        limit: Option<usize>,
        /// Build a local source index without sending excerpts to a model
        #[arg(long)]
        index_only: bool,
    },
}

#[derive(Subcommand)]
enum DaemonAction {
    /// Start the foreground local HTTP daemon, passive collector, and wiki watcher
    Start,
}

#[derive(Subcommand)]
enum MachineAction {
    Enroll {
        #[arg(long)]
        hub: String,
        #[arg(long)]
        code: String,
        /// Allow enrolling against a remote HTTP (non-HTTPS) Hub URL
        #[arg(long)]
        allow_insecure_http: bool,
    },
    Status,
    /// Remove local Hub pairing (machine.key) so this machine can be re-enrolled
    Unbind,
}

#[derive(Subcommand)]
enum SessionAction {
    /// List active/recent agent sessions
    Ls {
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Peek at another session's mission, rolling digest, and recent memories
    Peek {
        session_id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum DataAction {
    /// Migrate local AMEM database, Wiki, and pairing credentials to a new folder (e.g. D:\amem\data)
    Migrate {
        #[arg(long)]
        to: PathBuf,
    },
    /// Print the active local data directory
    Path,
}

#[derive(Subcommand)]
enum WikiAction {
    /// List indexed Wiki pages
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Read a Wiki page or specific heading section
    Read {
        slug: String,
        #[arg(short, long)]
        section: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let command = cli.command.unwrap_or(Commands::Up { port: None });
    if let Commands::Up { port } = command {
        return personal::start(cli.config, port).await;
    }
    if let Commands::Open { port } = command {
        return cli::workspace::open(cli.config, port).await;
    }
    if let Commands::InstallMcp { agent, dry_run, data_dir, port } = &command {
        return cli::mcp_install::install(*agent, *dry_run, cli.config.as_deref(), data_dir.as_deref(), *port);
    }
    let resolved_config_path = cli.config.clone().unwrap_or_else(config::config_path);
    let cfg = match (&command, cli.config) {
        (Commands::Machine { .. } | Commands::Install { .. } | Commands::Data { .. } | Commands::MergeArchive { .. }, _) => config::AppConfig::default(),
        (Commands::Hub { .. }, path) => config::load_config_from(&path.unwrap_or_else(config::config_path))?,
        (_, Some(path)) => {
            let cfg = config::load_config_from(&path)?;
            config::ensure_layout(&cfg)?;
            cfg
        }
        (_, None) => config::load_config()?,
    };

    match command {
        Commands::Up { .. } | Commands::Open { .. } => unreachable!("handled before legacy entry points"),
        Commands::MergeArchive { archive, target, apply } => cli::archive::merge(&archive, &target, apply),
        Commands::Hub { bind, data, ui } => hub::run(
            cfg,
            bind,
            data.unwrap_or_else(|| config::data_dir().join("hub")),
            ui.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("harness/pi/ui/dist")),
        ).await,
        Commands::Edge { action: DaemonAction::Start } => hub::edge::start(cfg, &resolved_config_path).await,
        Commands::Machine { action } => match action {
            MachineAction::Enroll {
                hub,
                code,
                allow_insecure_http,
            } => hub::edge::enroll(&hub, &code, allow_insecure_http).await,
            MachineAction::Status => hub::edge::status(),
            MachineAction::Unbind => hub::edge::unbind(),
        },
        Commands::Daemon { action } => match action {
            DaemonAction::Start => daemon::server::run_daemon(cfg).await,
        },
        Commands::Status { json } => cli::commands::cmd_status(&cfg, json).await,
        Commands::Doctor { json } => cli::commands::cmd_doctor(&cfg, json).await,
        Commands::Eval { fixtures, json } => cli::eval::run(&cfg, &fixtures, json).await,
        Commands::Recall {
            query,
            keywords,
            agent,
            session,
            top_k,
            json,
        } => cli::commands::cmd_recall(&cfg, query, keywords, agent, session, top_k, json).await,
        Commands::Remember {
            content,
            context,
            gotcha,
            keywords,
            scope,
            domain,
            mem_type,
            agent,
            session,
            importance,
            json,
        } => {
            cli::commands::cmd_remember(
                &cfg, content, context, gotcha, keywords, scope, domain, mem_type, agent, session,
                importance, json,
            )
            .await
        }
        Commands::Reinforce {
            target_id,
            target_type,
            signal,
            agent,
        } => cli::commands::cmd_reinforce(&cfg, target_id, target_type, signal, agent).await,
        Commands::Session { action } => match action {
            SessionAction::Ls { all, json } => cli::commands::cmd_session_ls(&cfg, all, json).await,
            SessionAction::Peek { session_id, json } => {
                cli::commands::cmd_session_peek(&cfg, session_id, json).await
            }
        },
        Commands::Wiki { action } => match action {
            WikiAction::Ls { json } => cli::commands::cmd_wiki_ls(&cfg, json).await,
            WikiAction::Read {
                slug,
                section,
                json,
            } => cli::commands::cmd_wiki_read(&cfg, slug, section, json).await,
        },
        Commands::Consolidate { compact, distill } => {
            cli::commands::cmd_consolidate(&cfg, compact, distill).await
        }
        Commands::Mcp { port } => {
            let mut cfg = cfg;
            cfg.daemon.port = port.unwrap_or(cfg.daemon.port);
            mcp::stdio_server::run_mcp_stdio(cfg).await
        }
        Commands::InstallMcp { .. } => unreachable!("handled before loading Amem configuration"),
        Commands::Hook { agent } => cli::hook::cmd_hook(&cfg, &agent).await,
        Commands::Install { agent, dry_run } => cli::hook::cmd_install(&agent, dry_run),
        Commands::Data { action } => match action {
            DataAction::Path => {
                println!("{}", config::data_dir().display());
                Ok(())
            }
            DataAction::Migrate { to } => cli::commands::cmd_data_migrate(&to),
        },
        Commands::History { action } => match action {
            HistoryAction::Import { input } => collector::history::import(input.as_deref()),
            HistoryAction::Optimize => collector::history::optimize(),
            HistoryAction::Clean { apply } => collector::history::clean(apply),
            HistoryAction::Wiki { jobs, limit, index_only } => {
                wiki::history::build(&cfg, jobs, limit, index_only).await
            }
        },
    }
}
