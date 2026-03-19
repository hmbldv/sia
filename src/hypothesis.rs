use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use tracing::{debug, info};

use crate::config::{Direction, SiaConfig};
use crate::history::ExperimentRecord;
use crate::providers::{LlmResponse, Provider};

/// A proposed change from the LLM.
#[derive(Debug, Clone)]
pub struct Hypothesis {
    /// One-line description of the change.
    pub description: String,
    /// New file contents keyed by target path.
    pub changes: Vec<(PathBuf, String)>,
    /// Tokens used for this hypothesis.
    pub tokens_used: u32,
}

/// Generates hypotheses by prompting an LLM.
pub struct HypothesisGenerator {
    goal: Option<String>,
    constraints: Vec<String>,
    direction: Direction,
}

impl HypothesisGenerator {
    pub fn new(config: &SiaConfig) -> Self {
        Self {
            goal: config.goal.clone(),
            constraints: config.constraints.clone(),
            direction: config.direction,
        }
    }

    /// Generate a hypothesis for improving the target.
    pub async fn generate(
        &self,
        provider: &dyn Provider,
        targets: &[PathBuf],
        current_contents: &[(PathBuf, String)],
        current_metric: f64,
        best_metric: f64,
        history: &[ExperimentRecord],
        max_tokens: u32,
    ) -> Result<Hypothesis> {
        let prompt = self.build_prompt(
            targets,
            current_contents,
            current_metric,
            best_metric,
            history,
        );

        debug!("Sending hypothesis prompt ({} chars) to {}", prompt.len(), provider.name());

        let response = provider
            .complete(&prompt, max_tokens)
            .await
            .context("LLM hypothesis generation failed")?;

        info!(
            "LLM response: {} tokens (in: {}, out: {})",
            response.total_tokens(),
            response.input_tokens,
            response.output_tokens
        );

        self.parse_response(&response, targets)
    }

    fn build_prompt(
        &self,
        targets: &[PathBuf],
        current_contents: &[(PathBuf, String)],
        current_metric: f64,
        best_metric: f64,
        history: &[ExperimentRecord],
    ) -> String {
        let mut prompt = String::new();

        prompt.push_str("# Self-Improvement Task\n\n");

        // Goal
        if let Some(goal) = &self.goal {
            prompt.push_str(&format!("## Goal\n{}\n\n", goal));
        }

        // Current state
        prompt.push_str("## Current State\n\n");
        for (path, content) in current_contents {
            prompt.push_str(&format!(
                "### Target file: {}\n```\n{}\n```\n\n",
                path.display(),
                content
            ));
        }

        // Experiment history (last 5)
        if !history.is_empty() {
            prompt.push_str("## Experiment History (last 5)\n\n");
            prompt.push_str("| Iter | Hypothesis | Metric Before | Metric After | Result |\n");
            prompt.push_str("|------|------------|---------------|--------------|--------|\n");
            for record in history.iter().rev().take(5).rev() {
                let result = if record.kept { "KEPT" } else { "reverted" };
                prompt.push_str(&format!(
                    "| {} | {} | {:.4} | {:.4} | {} |\n",
                    record.iteration,
                    record.hypothesis,
                    record.metric_before,
                    record.metric_after,
                    result
                ));
            }
            prompt.push('\n');
        }

        // Constraints
        if !self.constraints.is_empty() {
            prompt.push_str("## Constraints\n");
            for c in &self.constraints {
                prompt.push_str(&format!("- {}\n", c));
            }
            prompt.push('\n');
        }

        // Task
        prompt.push_str("## Your Task\n\n");
        prompt.push_str("Propose a single, focused change to improve the metric.\n\n");
        prompt.push_str(&format!(
            "Current metric: {:.4} ({} is better)\n",
            current_metric, self.direction
        ));
        prompt.push_str(&format!("Best so far: {:.4}\n\n", best_metric));

        prompt.push_str("Think about:\n");
        prompt.push_str("1. What patterns worked in previous iterations?\n");
        prompt.push_str("2. What hasn't been tried yet?\n");
        prompt.push_str("3. What's the simplest change that could help?\n\n");

        prompt.push_str("Respond with EXACTLY this format:\n\n");
        prompt.push_str("HYPOTHESIS: One sentence describing your change\n\n");

        for target in targets {
            prompt.push_str(&format!(
                "CHANGE[{}]:\n```\nThe exact file content after your modification (full file)\n```\n\n",
                target.display()
            ));
        }

        prompt
    }

    fn parse_response(
        &self,
        response: &LlmResponse,
        targets: &[PathBuf],
    ) -> Result<Hypothesis> {
        let content = &response.content;

        // Extract hypothesis description
        let description = content
            .lines()
            .find(|line| line.starts_with("HYPOTHESIS:"))
            .map(|line| line.trim_start_matches("HYPOTHESIS:").trim().to_string())
            .unwrap_or_else(|| "No hypothesis description provided".to_string());

        // Extract changes for each target
        let mut changes = Vec::new();

        for target in targets {
            let target_str = target.display().to_string();
            let marker = format!("CHANGE[{}]:", target_str);

            // Also try with just the filename
            let filename = target
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            let alt_marker = format!("CHANGE[{}]:", filename);

            let change_content = self
                .extract_change_block(content, &marker)
                .or_else(|| self.extract_change_block(content, &alt_marker))
                .or_else(|| {
                    // If there's only one target, try to find any code block after CHANGE
                    if targets.len() == 1 {
                        self.extract_single_change_block(content)
                    } else {
                        None
                    }
                });

            match change_content {
                Some(new_content) => {
                    changes.push((target.clone(), new_content));
                }
                None => {
                    bail!(
                        "LLM response missing CHANGE block for target: {}",
                        target.display()
                    );
                }
            }
        }

        Ok(Hypothesis {
            description,
            changes,
            tokens_used: response.total_tokens(),
        })
    }

    /// Extract content from a CHANGE[...]: block with a code fence.
    fn extract_change_block(&self, content: &str, marker: &str) -> Option<String> {
        let marker_pos = content.find(marker)?;
        let after_marker = &content[marker_pos + marker.len()..];

        self.extract_code_block(after_marker)
    }

    /// Extract a single change block when there's only one target.
    fn extract_single_change_block(&self, content: &str) -> Option<String> {
        // Look for CHANGE: or CHANGE[anything]:
        let change_pos = content.find("CHANGE")?;
        let after_change = &content[change_pos..];
        // Find the colon after CHANGE
        let colon_pos = after_change.find(':')?;
        let after_colon = &after_change[colon_pos + 1..];

        self.extract_code_block(after_colon)
    }

    /// Extract content from inside a fenced code block.
    fn extract_code_block(&self, text: &str) -> Option<String> {
        let trimmed = text.trim_start();

        // Find opening ```
        let fence_start = trimmed.find("```")?;
        let after_fence = &trimmed[fence_start + 3..];

        // Skip optional language identifier on the same line
        let content_start = after_fence.find('\n')? + 1;
        let block_content = &after_fence[content_start..];

        // Find closing ```
        let fence_end = block_content.find("```")?;
        let extracted = &block_content[..fence_end];

        // Remove trailing newline if present
        let result = extracted.trim_end_matches('\n').to_string();
        if result.is_empty() {
            None
        } else {
            Some(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_single_target() {
        let gen = HypothesisGenerator {
            goal: None,
            constraints: vec![],
            direction: Direction::Maximize,
        };

        let response = LlmResponse {
            content: r#"HYPOTHESIS: Add more test cases

CHANGE[test.txt]:
```
line 1
line 2
line 3
```
"#
            .to_string(),
            input_tokens: 100,
            output_tokens: 50,
        };

        let targets = vec![PathBuf::from("test.txt")];
        let result = gen.parse_response(&response, &targets).unwrap();

        assert_eq!(result.description, "Add more test cases");
        assert_eq!(result.changes.len(), 1);
        assert_eq!(result.changes[0].1, "line 1\nline 2\nline 3");
    }

    #[test]
    fn test_extract_code_block() {
        let gen = HypothesisGenerator {
            goal: None,
            constraints: vec![],
            direction: Direction::Maximize,
        };

        let text = "some intro\n```python\nprint('hello')\n```\nmore text";
        let result = gen.extract_code_block(text).unwrap();
        assert_eq!(result, "print('hello')");
    }
}
