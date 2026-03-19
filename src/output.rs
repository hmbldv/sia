//! Structured output handling for SIA
//!
//! Level 2: Robustness - JSON output mode for reliable metric extraction

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Structured evaluation result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalOutput {
    pub metric: f64,
    #[serde(default)]
    pub metrics: HashMap<String, f64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default = "default_true")]
    pub success: bool,
    #[serde(default)]
    pub error: Option<String>,
}

fn default_true() -> bool {
    true
}

impl EvalOutput {
    pub fn from_json(json: &str) -> Result<Self> {
        serde_json::from_str(json).map_err(|e| anyhow::anyhow!("Failed to parse eval JSON: {}", e))
    }

    pub fn from_key_value(output: &str, metric_key: &str) -> Result<Self> {
        let mut metrics = HashMap::new();

        for line in output.lines() {
            if let Some((key, value)) = line.split_once(':') {
                let key = key.trim();
                let value = value.trim();
                if let Ok(v) = value.parse::<f64>() {
                    metrics.insert(key.to_string(), v);
                }
            }
        }

        let metric = metrics
            .get(metric_key)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("Metric '{}' not found", metric_key))?;

        Ok(Self {
            metric,
            metrics,
            summary: None,
            success: true,
            error: None,
        })
    }

    pub fn from_regex(output: &str, pattern: &str) -> Result<Self> {
        let re =
            regex::Regex::new(pattern).map_err(|e| anyhow::anyhow!("Invalid pattern: {}", e))?;

        let caps = re
            .captures(output)
            .ok_or_else(|| anyhow::anyhow!("Pattern not found in output"))?;

        let metric_str = caps
            .get(1)
            .ok_or_else(|| anyhow::anyhow!("Pattern must have a capture group"))?
            .as_str();

        let metric: f64 = metric_str
            .parse()
            .map_err(|e| anyhow::anyhow!("Failed to parse metric: {}", e))?;

        Ok(Self {
            metric,
            metrics: HashMap::new(),
            summary: None,
            success: true,
            error: None,
        })
    }
}

/// Output format for SIA results
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutputFormat {
    Human,
    Json,
    Sia,
}

impl OutputFormat {
    pub fn from_str(s: &str) -> Result<Self> {
        match s.to_lowercase().as_str() {
            "human" => Ok(Self::Human),
            "json" => Ok(Self::Json),
            "sia" => Ok(Self::Sia),
            _ => bail!("Unknown output format: {}", s),
        }
    }
}

/// Structured hypothesis from LLM
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HypothesisOutput {
    pub hypothesis: String,
    pub content: String,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub confidence: Option<f64>,
}

impl HypothesisOutput {
    pub fn from_json(json: &str) -> Result<Self> {
        // Try direct parse
        if let Ok(output) = serde_json::from_str::<Self>(json) {
            return Ok(output);
        }

        // Try to extract JSON from markdown code block
        let fence_re = regex::Regex::new(r"```(?:json)?\s*\n?([\s\S]*?)\n?```").unwrap();
        if let Some(caps) = fence_re.captures(json) {
            if let Some(inner) = caps.get(1) {
                if let Ok(output) = serde_json::from_str::<Self>(inner.as_str()) {
                    return Ok(output);
                }
            }
        }

        bail!("Could not parse hypothesis from LLM output")
    }

    pub fn from_text(text: &str, original: &str) -> Result<Self> {
        let hypothesis = text
            .lines()
            .find(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .unwrap_or("Improve the file")
            .to_string();

        // Look for code block
        let fence_re = regex::Regex::new(r"```[\w]*\n([\s\S]*?)\n```").unwrap();
        let content = fence_re
            .captures(text)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
            .unwrap_or_else(|| original.to_string());

        Ok(Self {
            hypothesis,
            content,
            reasoning: None,
            confidence: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_eval_output_json() {
        let json = r#"{"metric": 85.5, "success": true}"#;
        let output = EvalOutput::from_json(json).unwrap();
        assert_eq!(output.metric, 85.5);
    }

    #[test]
    fn test_eval_output_key_value() {
        let text = "tokens: 100\ncomposite_score: 90.5";
        let output = EvalOutput::from_key_value(text, "composite_score").unwrap();
        assert_eq!(output.metric, 90.5);
    }
}
