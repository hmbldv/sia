use std::process::Command;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use regex::Regex;
use tracing::{debug, info, warn};

use crate::config::{MetricMode, SiaConfig};

/// Result of running an evaluation command.
#[derive(Debug, Clone)]
pub struct EvalResult {
    /// Extracted numeric metric.
    pub metric: f64,
    /// Raw stdout output.
    pub stdout: String,
    /// Raw stderr output.
    pub stderr: String,
    /// How long the evaluation took.
    pub duration: Duration,
    /// Exit code.
    pub exit_code: Option<i32>,
}

/// Runs evaluation commands and extracts metrics.
pub struct Evaluator {
    command: String,
    extractor: MetricExtractor,
    timeout: Duration,
}

enum MetricExtractor {
    Regex(Regex),
    JsonPointer(String),
}

impl Evaluator {
    /// Create a new evaluator from config.
    pub fn new(config: &SiaConfig) -> Result<Self> {
        let extractor = match &config.metric_mode {
            MetricMode::Regex => {
                let re = Regex::new(&config.metric_pattern)
                    .with_context(|| format!("Invalid metric regex: {}", config.metric_pattern))?;
                if re.captures_len() < 2 {
                    bail!(
                        "Metric regex must have at least one capture group: {}",
                        config.metric_pattern
                    );
                }
                MetricExtractor::Regex(re)
            }
            MetricMode::Json => {
                let pointer = config
                    .metric_json_pointer
                    .clone()
                    .unwrap_or_else(|| "/metric".to_string());
                MetricExtractor::JsonPointer(pointer)
            }
        };

        Ok(Self {
            command: config.evaluate_cmd.clone(),
            extractor,
            timeout: config.limits.eval_timeout(),
        })
    }

    /// Run the evaluation command and extract the metric.
    pub fn run(&self, workdir: &std::path::Path) -> Result<EvalResult> {
        info!("Running evaluation: {}", self.command);
        let start = Instant::now();

        let output = Command::new("sh")
            .arg("-c")
            .arg(&self.command)
            .current_dir(workdir)
            .output()
            .context("Failed to execute evaluation command")?;

        let duration = start.elapsed();
        if duration > self.timeout {
            warn!(
                "Evaluation took {:.1}s (timeout: {}s)",
                duration.as_secs_f64(),
                self.timeout.as_secs()
            );
        }

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        let exit_code = output.status.code();

        debug!("Eval exit code: {:?}, duration: {:.1}s", exit_code, duration.as_secs_f64());

        if !output.status.success() {
            warn!(
                "Evaluation command exited with code {:?}\nstderr: {}",
                exit_code,
                stderr.lines().take(10).collect::<Vec<_>>().join("\n")
            );
        }

        // Combine stdout and stderr for metric extraction
        let combined = format!("{}\n{}", stdout, stderr);
        let metric = self.extract_metric(&combined)?;

        info!("Extracted metric: {}", metric);

        Ok(EvalResult {
            metric,
            stdout,
            stderr,
            duration,
            exit_code,
        })
    }

    /// Extract a numeric metric from evaluation output.
    fn extract_metric(&self, output: &str) -> Result<f64> {
        match &self.extractor {
            MetricExtractor::Regex(re) => {
                let caps = re
                    .captures(output)
                    .context("Metric regex did not match evaluation output")?;
                let value_str = caps
                    .get(1)
                    .context("Metric regex has no capture group 1")?
                    .as_str();
                let value: f64 = value_str
                    .parse()
                    .with_context(|| format!("Failed to parse metric value '{}' as f64", value_str))?;
                Ok(value)
            }
            MetricExtractor::JsonPointer(pointer) => {
                let json: serde_json::Value = serde_json::from_str(output.trim())
                    .context("Evaluation output is not valid JSON")?;
                let value = json
                    .pointer(pointer)
                    .with_context(|| format!("JSON pointer '{}' not found in output", pointer))?;
                value
                    .as_f64()
                    .with_context(|| format!("Value at '{}' is not a number: {}", pointer, value))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_regex_extraction() {
        let re = Regex::new(r"(\d+) passed").unwrap();
        let extractor = MetricExtractor::Regex(re);
        let evaluator = Evaluator {
            command: String::new(),
            extractor,
            timeout: Duration::from_secs(60),
        };

        let result = evaluator.extract_metric("test result: 42 passed, 0 failed");
        assert_eq!(result.unwrap(), 42.0);
    }

    #[test]
    fn test_regex_float_extraction() {
        let re = Regex::new(r"success_rate: ([\d.]+)").unwrap();
        let extractor = MetricExtractor::Regex(re);
        let evaluator = Evaluator {
            command: String::new(),
            extractor,
            timeout: Duration::from_secs(60),
        };

        let result = evaluator.extract_metric("success_rate: 0.85");
        assert_eq!(result.unwrap(), 0.85);
    }

    #[test]
    fn test_json_extraction() {
        let extractor = MetricExtractor::JsonPointer("/metric".to_string());
        let evaluator = Evaluator {
            command: String::new(),
            extractor,
            timeout: Duration::from_secs(60),
        };

        let result = evaluator.extract_metric(r#"{"metric": 0.95, "details": {}}"#);
        assert_eq!(result.unwrap(), 0.95);
    }

    #[test]
    fn test_regex_no_match() {
        let re = Regex::new(r"(\d+) passed").unwrap();
        let extractor = MetricExtractor::Regex(re);
        let evaluator = Evaluator {
            command: String::new(),
            extractor,
            timeout: Duration::from_secs(60),
        };

        let result = evaluator.extract_metric("no match here");
        assert!(result.is_err());
    }
}
