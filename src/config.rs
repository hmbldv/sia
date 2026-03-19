use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Direction of metric improvement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Minimize,
    Maximize,
}

impl Direction {
    /// Returns true if `new` is better than `old` in this direction.
    pub fn is_improvement(&self, old: f64, new: f64) -> bool {
        match self {
            Direction::Maximize => new > old,
            Direction::Minimize => new < old,
        }
    }
}

impl std::fmt::Display for Direction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Direction::Maximize => write!(f, "maximize"),
            Direction::Minimize => write!(f, "minimize"),
        }
    }
}

/// Resource limits for an experiment session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceLimits {
    /// Maximum number of iterations (default: 50).
    #[serde(default = "default_max_iterations")]
    pub max_iterations: u32,

    /// Wall-clock timeout in seconds (default: 1800 = 30 min).
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,

    /// Max tokens per LLM call (default: 4096).
    #[serde(default = "default_max_tokens")]
    pub max_tokens_per_iter: u32,

    /// Max seconds per evaluation command (default: 300 = 5 min).
    #[serde(default = "default_max_eval")]
    pub max_eval_seconds: u64,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_iterations: default_max_iterations(),
            timeout_seconds: default_timeout(),
            max_tokens_per_iter: default_max_tokens(),
            max_eval_seconds: default_max_eval(),
        }
    }
}

impl ResourceLimits {
    pub fn timeout_duration(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds)
    }

    pub fn eval_timeout(&self) -> Duration {
        Duration::from_secs(self.max_eval_seconds)
    }
}

fn default_max_iterations() -> u32 {
    50
}
fn default_timeout() -> u64 {
    1800
}
fn default_max_tokens() -> u32 {
    4096
}
fn default_max_eval() -> u64 {
    300
}

/// LLM provider selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    Anthropic,
    OpenAI,
    Ollama,
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProviderKind::Anthropic => write!(f, "anthropic"),
            ProviderKind::OpenAI => write!(f, "openai"),
            ProviderKind::Ollama => write!(f, "ollama"),
        }
    }
}

/// LLM configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// Provider to use.
    pub provider: ProviderKind,

    /// Model name (e.g., "claude-sonnet-4", "gpt-4o", "llama3").
    pub model: String,

    /// Environment variable holding the API key.
    #[serde(default)]
    pub api_key_env: Option<String>,

    /// Base URL override (primarily for Ollama).
    #[serde(default)]
    pub base_url: Option<String>,

    /// Temperature for generation (default: 0.7).
    #[serde(default = "default_temperature")]
    pub temperature: f32,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: ProviderKind::Anthropic,
            model: "claude-sonnet-4-20250514".to_string(),
            api_key_env: Some("ANTHROPIC_API_KEY".to_string()),
            base_url: None,
            temperature: default_temperature(),
        }
    }
}

fn default_temperature() -> f32 {
    0.7
}

/// Metric extraction mode.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MetricMode {
    /// Extract metric via regex capture group.
    Regex,
    /// Extract metric from JSON output via pointer path.
    Json,
}

impl Default for MetricMode {
    fn default() -> Self {
        MetricMode::Regex
    }
}

/// Checkpoint strategy.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckpointStrategy {
    /// Auto-detect: git if in repo, else file copy.
    Auto,
    /// Always use git commits.
    Git,
    /// Always use file copies.
    File,
}

impl Default for CheckpointStrategy {
    fn default() -> Self {
        CheckpointStrategy::Auto
    }
}

/// Failure handling configuration (ADR-SIA-9).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureConfig {
    /// Consecutive failures before auto-pause (default: 10).
    #[serde(default = "default_consecutive_limit")]
    pub consecutive_limit: u32,

    /// Base backoff for transient failures in ms (default: 1000).
    #[serde(default = "default_backoff_base")]
    pub backoff_base_ms: u64,

    /// Max backoff in ms (default: 30000).
    #[serde(default = "default_backoff_max")]
    pub backoff_max_ms: u64,
}

impl Default for FailureConfig {
    fn default() -> Self {
        Self {
            consecutive_limit: default_consecutive_limit(),
            backoff_base_ms: default_backoff_base(),
            backoff_max_ms: default_backoff_max(),
        }
    }
}

fn default_consecutive_limit() -> u32 {
    10
}
fn default_backoff_base() -> u64 {
    1000
}
fn default_backoff_max() -> u64 {
    30000
}

/// Top-level configuration for a SIA session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiaConfig {
    /// Files the agent can modify.
    pub targets: Vec<PathBuf>,

    /// Command to run for evaluation (must output metric).
    pub evaluate_cmd: String,

    /// Pattern to extract numeric metric from evaluation output.
    pub metric_pattern: String,

    /// How to extract the metric.
    #[serde(default)]
    pub metric_mode: MetricMode,

    /// JSON pointer path (for metric_mode: json).
    #[serde(default)]
    pub metric_json_pointer: Option<String>,

    /// Direction of improvement.
    pub direction: Direction,

    /// Resource limits.
    #[serde(default)]
    pub limits: ResourceLimits,

    /// LLM provider config.
    #[serde(default)]
    pub llm: LlmConfig,

    /// Human-readable goal description.
    #[serde(default)]
    pub goal: Option<String>,

    /// Constraints the agent must respect.
    #[serde(default)]
    pub constraints: Vec<String>,

    /// Checkpoint strategy.
    #[serde(default)]
    pub checkpoint_strategy: CheckpointStrategy,

    /// Failure handling config.
    #[serde(default)]
    pub failure: FailureConfig,

    /// Working directory (defaults to current dir).
    #[serde(default)]
    pub workdir: Option<PathBuf>,
}

impl SiaConfig {
    /// Load config from a YAML file.
    pub fn from_yaml(path: &std::path::Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read config file: {}", path.display()))?;
        let config: SiaConfig = serde_yaml::from_str(&content)
            .with_context(|| format!("Failed to parse config file: {}", path.display()))?;
        Ok(config)
    }

    /// Get the effective working directory.
    pub fn effective_workdir(&self) -> PathBuf {
        self.workdir
            .clone()
            .unwrap_or_else(|| std::env::current_dir().expect("Failed to get current directory"))
    }
}
