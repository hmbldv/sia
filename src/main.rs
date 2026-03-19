use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tracing::info;
use tracing_subscriber::EnvFilter;

use sia::checkpoint::CheckpointManager;
use sia::config::{
    CheckpointStrategy, Direction, LlmConfig, MetricMode, ProviderKind, ResourceLimits, SiaConfig,
};
use sia::engine::Engine;
use sia::evaluator::Evaluator;
use sia::history::HistoryStore;
use sia::providers;

#[derive(Parser)]
#[command(
    name = "sia",
    version,
    about = "Self-Improving Agents — Autonomous experiment loop for any measurable artifact"
)]
struct Cli {
    /// Path to YAML config file (overrides CLI flags).
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,

    /// Database path for experiment history.
    #[arg(long, global = true, env = "SIA_DB_PATH")]
    db_path: Option<PathBuf>,

    /// Log level (trace, debug, info, warn, error).
    #[arg(long, global = true, default_value = "info", env = "SIA_LOG")]
    log_level: String,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Run the improvement loop.
    Run {
        /// Target file(s) to improve.
        #[arg(short, long, required_unless_present = "config")]
        target: Vec<PathBuf>,

        /// Evaluation command (must output metric).
        #[arg(short, long, required_unless_present = "config")]
        evaluate: Option<String>,

        /// Regex pattern to extract metric (must have one capture group).
        #[arg(short, long, required_unless_present = "config")]
        metric: Option<String>,

        /// Metric extraction mode.
        #[arg(long, default_value = "regex")]
        metric_mode: String,

        /// JSON pointer for metric (when metric_mode=json).
        #[arg(long)]
        json_pointer: Option<String>,

        /// Direction of improvement.
        #[arg(short, long, default_value = "maximize")]
        direction: String,

        /// Maximum iterations.
        #[arg(long, default_value = "50")]
        max_iterations: u32,

        /// Timeout in minutes.
        #[arg(long, default_value = "30")]
        timeout: u64,

        /// Max tokens per LLM call.
        #[arg(long, default_value = "4096")]
        max_tokens: u32,

        /// Max seconds per evaluation.
        #[arg(long, default_value = "300")]
        max_eval_seconds: u64,

        /// LLM provider (anthropic, openai, ollama).
        #[arg(long, default_value = "anthropic")]
        provider: String,

        /// LLM model name.
        #[arg(long, default_value = "claude-sonnet-4-20250514")]
        model: String,

        /// Environment variable holding API key.
        #[arg(long)]
        api_key_env: Option<String>,

        /// LLM base URL override.
        #[arg(long)]
        base_url: Option<String>,

        /// Temperature for LLM generation.
        #[arg(long, default_value = "0.7")]
        temperature: f32,

        /// Human-readable goal description.
        #[arg(long)]
        goal: Option<String>,

        /// Constraints (can be repeated).
        #[arg(long)]
        constraint: Vec<String>,

        /// Checkpoint strategy (auto, git, file).
        #[arg(long, default_value = "auto")]
        checkpoint: String,

        /// Working directory.
        #[arg(long)]
        workdir: Option<PathBuf>,
    },

    /// Dry run showing what would happen.
    Plan {
        /// Target file(s).
        #[arg(short, long, required_unless_present = "config")]
        target: Vec<PathBuf>,

        /// Evaluation command.
        #[arg(short, long, required_unless_present = "config")]
        evaluate: Option<String>,

        /// Metric regex pattern.
        #[arg(short, long, required_unless_present = "config")]
        metric: Option<String>,

        /// Direction of improvement.
        #[arg(short, long, default_value = "maximize")]
        direction: String,

        /// LLM provider.
        #[arg(long, default_value = "anthropic")]
        provider: String,

        /// LLM model name.
        #[arg(long, default_value = "claude-sonnet-4-20250514")]
        model: String,

        /// API key env var.
        #[arg(long)]
        api_key_env: Option<String>,

        /// Human-readable goal.
        #[arg(long)]
        goal: Option<String>,
    },

    /// Resume an interrupted session.
    Resume {
        /// Session ID to resume.
        #[arg(long)]
        session_id: String,
    },

    /// View experiment history.
    History {
        /// Filter by target file.
        #[arg(short, long)]
        target: Option<String>,

        /// Number of sessions to show.
        #[arg(short, long, default_value = "10")]
        last: u32,

        /// Show iterations for a specific session.
        #[arg(long)]
        session_id: Option<String>,
    },

    /// Revert to a previous checkpoint.
    Rollback {
        /// Session ID to rollback.
        #[arg(long)]
        session_id: String,

        /// Specific iteration to rollback to (default: session start).
        #[arg(long)]
        iteration: Option<u32>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    // Initialize tracing
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(&cli.log_level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    match cli.command {
        Commands::Run {
            target,
            evaluate,
            metric,
            metric_mode,
            json_pointer,
            direction,
            max_iterations,
            timeout,
            max_tokens,
            max_eval_seconds,
            provider,
            model,
            api_key_env,
            base_url,
            temperature,
            goal,
            constraint,
            checkpoint,
            workdir,
        } => {
            let config = if let Some(config_path) = &cli.config {
                SiaConfig::from_yaml(config_path)?
            } else {
                build_config(
                    target,
                    evaluate.context("--evaluate is required")?,
                    metric.context("--metric is required")?,
                    &metric_mode,
                    json_pointer,
                    &direction,
                    max_iterations,
                    timeout,
                    max_tokens,
                    max_eval_seconds,
                    &provider,
                    model,
                    api_key_env,
                    base_url,
                    temperature,
                    goal,
                    constraint,
                    &checkpoint,
                    workdir,
                )?
            };

            let db_path = cli.db_path.unwrap_or_else(HistoryStore::default_path);
            let history = HistoryStore::open(&db_path)?;
            let evaluator = Evaluator::new(&config)?;
            let checkpoint_mgr =
                CheckpointManager::new(&config.effective_workdir(), &config.checkpoint_strategy)?;
            let provider = providers::create_provider(&config.llm)?;
            let engine = Engine::new(config, evaluator, checkpoint_mgr, history);

            engine.run(provider.as_ref()).await?;
        }

        Commands::Plan {
            target,
            evaluate,
            metric,
            direction,
            provider,
            model,
            api_key_env,
            goal,
        } => {
            let config = if let Some(config_path) = &cli.config {
                SiaConfig::from_yaml(config_path)?
            } else {
                build_config(
                    target,
                    evaluate.context("--evaluate is required")?,
                    metric.context("--metric is required")?,
                    "regex",
                    None,
                    &direction,
                    50,
                    30,
                    4096,
                    300,
                    &provider,
                    model,
                    api_key_env,
                    None,
                    0.7,
                    goal,
                    vec![],
                    "auto",
                    None,
                )?
            };

            let db_path = cli.db_path.unwrap_or_else(HistoryStore::default_path);
            let history = HistoryStore::open(&db_path)?;
            let evaluator = Evaluator::new(&config)?;
            let checkpoint_mgr =
                CheckpointManager::new(&config.effective_workdir(), &config.checkpoint_strategy)?;
            let provider = providers::create_provider(&config.llm)?;
            let engine = Engine::new(config, evaluator, checkpoint_mgr, history);

            engine.plan(provider.as_ref()).await?;
        }

        Commands::Resume { session_id } => {
            // For resume, we need a minimal config — the session has the context
            let config = if let Some(config_path) = &cli.config {
                SiaConfig::from_yaml(config_path)?
            } else {
                anyhow::bail!("--config is required for resume (need evaluation command and metric pattern)");
            };

            let db_path = cli.db_path.unwrap_or_else(HistoryStore::default_path);
            let history = HistoryStore::open(&db_path)?;
            let evaluator = Evaluator::new(&config)?;
            let checkpoint_mgr =
                CheckpointManager::new(&config.effective_workdir(), &config.checkpoint_strategy)?;
            let provider = providers::create_provider(&config.llm)?;
            let engine = Engine::new(config, evaluator, checkpoint_mgr, history);

            engine.resume(provider.as_ref(), &session_id).await?;
        }

        Commands::History {
            target,
            last,
            session_id,
        } => {
            let db_path = cli.db_path.unwrap_or_else(HistoryStore::default_path);
            let history = HistoryStore::open(&db_path)?;

            if let Some(sid) = session_id {
                // Show iterations for a specific session
                let session = history
                    .get_session(&sid)?
                    .context("Session not found")?;

                println!("Session: {}", session.id);
                println!("Target:  {}", session.target);
                println!("Status:  {}", session.status);
                if let Some(goal) = &session.goal {
                    println!("Goal:    {}", goal);
                }
                if let Some(baseline) = session.baseline_metric {
                    println!("Baseline: {:.4}", baseline);
                }
                if let Some(best) = session.best_metric {
                    println!("Best:    {:.4}", best);
                }
                println!("Iterations: {}", session.current_iteration);
                println!("Started: {}", session.started_at.format("%Y-%m-%d %H:%M:%S"));
                println!();

                let iterations = history.get_iterations(&sid, last)?;
                if iterations.is_empty() {
                    println!("No iterations recorded.");
                } else {
                    println!(
                        "{:<5} {:<40} {:>10} {:>10} {:>8} {:>6}",
                        "ITER", "HYPOTHESIS", "BEFORE", "AFTER", "RESULT", "TOKENS"
                    );
                    println!("{}", "-".repeat(85));
                    for record in iterations.iter().rev() {
                        let result = if record.kept {
                            "KEPT"
                        } else if record.error.is_some() {
                            "ERROR"
                        } else {
                            "revert"
                        };
                        let hyp = if record.hypothesis.len() > 38 {
                            format!("{}...", &record.hypothesis[..35])
                        } else {
                            record.hypothesis.clone()
                        };
                        println!(
                            "{:<5} {:<40} {:>10.4} {:>10.4} {:>8} {:>6}",
                            record.iteration,
                            hyp,
                            record.metric_before,
                            record.metric_after,
                            result,
                            record.tokens_used
                        );
                    }
                }
            } else {
                // List sessions
                let sessions = history.list_sessions(target.as_deref(), last)?;

                if sessions.is_empty() {
                    println!("No sessions found.");
                } else {
                    println!(
                        "{:<38} {:<30} {:>10} {:>10} {:>6} {:<10}",
                        "SESSION ID", "TARGET", "BASELINE", "BEST", "ITERS", "STATUS"
                    );
                    println!("{}", "-".repeat(110));
                    for s in &sessions {
                        let target_short = if s.target.len() > 28 {
                            format!("{}...", &s.target[..25])
                        } else {
                            s.target.clone()
                        };
                        println!(
                            "{:<38} {:<30} {:>10} {:>10} {:>6} {:<10}",
                            s.id,
                            target_short,
                            s.baseline_metric
                                .map(|m| format!("{:.4}", m))
                                .unwrap_or_else(|| "-".to_string()),
                            s.best_metric
                                .map(|m| format!("{:.4}", m))
                                .unwrap_or_else(|| "-".to_string()),
                            s.current_iteration,
                            s.status.to_string(),
                        );
                    }
                }
            }
        }

        Commands::Rollback {
            session_id,
            iteration,
        } => {
            let db_path = cli.db_path.unwrap_or_else(HistoryStore::default_path);
            let history = HistoryStore::open(&db_path)?;

            let session = history
                .get_session(&session_id)?
                .context("Session not found")?;

            info!("Rolling back session {} (target: {})", session_id, session.target);

            // For git-based rollback, find the checkpoint commit
            let workdir = std::env::current_dir()?;
            let checkpoint_mgr = CheckpointManager::new(&workdir, &CheckpointStrategy::Auto)?;

            if let Some(iter) = iteration {
                // Find the iteration record to get the diff info
                let iterations = history.get_iterations(&session_id, iter)?;
                let target_iter = iterations
                    .iter()
                    .find(|r| r.iteration == iter)
                    .context("Iteration not found")?;

                println!(
                    "Rolling back to before iteration {} (hypothesis: {})",
                    iter, target_iter.hypothesis
                );
            }

            // Try to find and revert to the session's starting state
            if let Some(head) = checkpoint_mgr.current_head()? {
                println!("Current HEAD: {}", &head[..8]);
                println!(
                    "To manually rollback, use: git log --oneline | grep 'sia: checkpoint'"
                );
            } else {
                println!("Not in a git repository. Check .sia/checkpoints/ for file backups.");
            }

            // List available checkpoints
            let sia_dir = workdir.join(".sia").join("checkpoints");
            if sia_dir.exists() {
                println!("\nAvailable file checkpoints:");
                for entry in std::fs::read_dir(&sia_dir)? {
                    let entry = entry?;
                    println!("  {}", entry.path().display());
                }
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_config(
    targets: Vec<PathBuf>,
    evaluate: String,
    metric: String,
    metric_mode: &str,
    json_pointer: Option<String>,
    direction: &str,
    max_iterations: u32,
    timeout_minutes: u64,
    max_tokens: u32,
    max_eval_seconds: u64,
    provider: &str,
    model: String,
    api_key_env: Option<String>,
    base_url: Option<String>,
    temperature: f32,
    goal: Option<String>,
    constraints: Vec<String>,
    checkpoint: &str,
    workdir: Option<PathBuf>,
) -> Result<SiaConfig> {
    let direction = match direction {
        "maximize" | "max" => Direction::Maximize,
        "minimize" | "min" => Direction::Minimize,
        _ => anyhow::bail!("Invalid direction: {} (use 'maximize' or 'minimize')", direction),
    };

    let provider_kind = match provider {
        "anthropic" | "claude" => ProviderKind::Anthropic,
        "openai" | "gpt" => ProviderKind::OpenAI,
        "ollama" | "local" => ProviderKind::Ollama,
        _ => anyhow::bail!("Invalid provider: {} (use 'anthropic', 'openai', or 'ollama')", provider),
    };

    let metric_mode = match metric_mode {
        "regex" => MetricMode::Regex,
        "json" => MetricMode::Json,
        _ => anyhow::bail!("Invalid metric mode: {} (use 'regex' or 'json')", metric_mode),
    };

    let checkpoint_strategy = match checkpoint {
        "auto" => CheckpointStrategy::Auto,
        "git" => CheckpointStrategy::Git,
        "file" => CheckpointStrategy::File,
        _ => anyhow::bail!(
            "Invalid checkpoint strategy: {} (use 'auto', 'git', or 'file')",
            checkpoint
        ),
    };

    let default_api_key_env = match provider_kind {
        ProviderKind::Anthropic => Some("ANTHROPIC_API_KEY".to_string()),
        ProviderKind::OpenAI => Some("OPENAI_API_KEY".to_string()),
        ProviderKind::Ollama => None,
    };

    Ok(SiaConfig {
        targets,
        evaluate_cmd: evaluate,
        metric_pattern: metric,
        metric_mode,
        metric_json_pointer: json_pointer,
        direction,
        limits: ResourceLimits {
            max_iterations,
            timeout_seconds: timeout_minutes * 60,
            max_tokens_per_iter: max_tokens,
            max_eval_seconds,
        },
        llm: LlmConfig {
            provider: provider_kind,
            model,
            api_key_env: api_key_env.or(default_api_key_env),
            base_url,
            temperature,
        },
        goal,
        constraints,
        checkpoint_strategy,
        failure: Default::default(),
        workdir,
    })
}
