use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::Utc;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::checkpoint::CheckpointManager;
use crate::config::SiaConfig;
use crate::evaluator::Evaluator;
use crate::history::{ExperimentRecord, HistoryStore, SessionStatus};
use crate::hypothesis::HypothesisGenerator;
use crate::providers::Provider;

/// The outcome of a completed engine run.
#[derive(Debug)]
pub struct RunOutcome {
    pub session_id: String,
    pub total_iterations: u32,
    pub improvements_found: u32,
    pub baseline_metric: f64,
    pub final_metric: f64,
    pub best_metric: f64,
    pub status: SessionStatus,
}

/// Reason the loop stopped.
#[derive(Debug)]
enum StopReason {
    MaxIterations,
    Timeout,
    ConsecutiveFailures(u32),
}

impl std::fmt::Display for StopReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StopReason::MaxIterations => write!(f, "reached max iterations"),
            StopReason::Timeout => write!(f, "timeout reached"),
            StopReason::ConsecutiveFailures(n) => {
                write!(f, "auto-paused after {} consecutive failures", n)
            }
        }
    }
}

/// Core improvement loop engine.
pub struct Engine {
    config: SiaConfig,
    evaluator: Evaluator,
    checkpoint_mgr: CheckpointManager,
    hypothesis_gen: HypothesisGenerator,
    history: HistoryStore,
}

impl Engine {
    /// Create a new engine from configuration.
    pub fn new(
        config: SiaConfig,
        evaluator: Evaluator,
        checkpoint_mgr: CheckpointManager,
        history: HistoryStore,
    ) -> Self {
        let hypothesis_gen = HypothesisGenerator::new(&config);
        Self {
            config,
            evaluator,
            checkpoint_mgr,
            hypothesis_gen,
            history,
        }
    }

    /// Run the full improvement loop.
    pub async fn run(&self, provider: &dyn Provider) -> Result<RunOutcome> {
        let workdir = self.config.effective_workdir();
        let targets: Vec<PathBuf> = self
            .config
            .targets
            .iter()
            .map(|t| {
                if t.is_absolute() {
                    t.clone()
                } else {
                    workdir.join(t)
                }
            })
            .collect();

        // Validate targets exist
        for target in &targets {
            if !target.exists() {
                anyhow::bail!("Target file does not exist: {}", target.display());
            }
        }

        let target_str = targets
            .iter()
            .map(|t| t.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");

        // Create session
        let session_id = self.history.create_session(
            &target_str,
            self.config.goal.as_deref(),
            None,
        )?;

        info!("Starting SIA session: {}", session_id);
        info!("Targets: {}", target_str);
        info!("Direction: {}", self.config.direction);
        info!("Max iterations: {}", self.config.limits.max_iterations);

        // Run initial evaluation to establish baseline
        info!("Running baseline evaluation...");
        let baseline_result = self.evaluator.run(&workdir)
            .context("Baseline evaluation failed")?;
        let baseline_metric = baseline_result.metric;

        self.history.set_baseline(&session_id, baseline_metric)?;
        info!("Baseline metric: {:.4}", baseline_metric);

        let start_time = Instant::now();
        let timeout = self.config.limits.timeout_duration();
        let max_iterations = self.config.limits.max_iterations;
        let consecutive_limit = self.config.failure.consecutive_limit;

        let mut current_metric = baseline_metric;
        let mut best_metric = baseline_metric;
        let mut consecutive_failures: u32 = 0;
        let mut improvements_found: u32 = 0;
        let mut iteration: u32 = 0;
        let stop_reason: Option<StopReason>;

        // Main improvement loop
        loop {
            iteration += 1;

            // Check termination conditions
            if iteration > max_iterations {
                stop_reason = Some(StopReason::MaxIterations);
                break;
            }

            if start_time.elapsed() > timeout {
                stop_reason = Some(StopReason::Timeout);
                break;
            }

            if consecutive_failures >= consecutive_limit {
                stop_reason = Some(StopReason::ConsecutiveFailures(consecutive_failures));
                break;
            }

            info!("--- Iteration {}/{} ---", iteration, max_iterations);

            match self
                .run_iteration(
                    provider,
                    &session_id,
                    iteration,
                    &targets,
                    &workdir,
                    current_metric,
                    best_metric,
                )
                .await
            {
                Ok(iter_result) => {
                    if iter_result.kept {
                        current_metric = iter_result.metric_after;
                        if self
                            .config
                            .direction
                            .is_improvement(best_metric, current_metric)
                        {
                            best_metric = current_metric;
                        }
                        improvements_found += 1;
                        consecutive_failures = 0;
                        info!(
                            "IMPROVEMENT: {:.4} -> {:.4} (best: {:.4})",
                            iter_result.metric_before, iter_result.metric_after, best_metric
                        );
                    } else {
                        consecutive_failures += 1;
                        info!(
                            "No improvement: {:.4} -> {:.4} (consecutive failures: {})",
                            iter_result.metric_before,
                            iter_result.metric_after,
                            consecutive_failures
                        );
                    }
                }
                Err(e) => {
                    consecutive_failures += 1;
                    error!(
                        "Iteration {} failed: {} (consecutive failures: {})",
                        iteration, e, consecutive_failures
                    );

                    // Record the failed iteration
                    let record = ExperimentRecord {
                        id: Uuid::new_v4().to_string(),
                        session_id: session_id.clone(),
                        iteration,
                        hypothesis: "N/A (iteration failed)".to_string(),
                        change_diff: String::new(),
                        metric_before: current_metric,
                        metric_after: current_metric,
                        improved: false,
                        kept: false,
                        duration_ms: 0,
                        tokens_used: 0,
                        error: Some(e.to_string()),
                        timestamp: Utc::now(),
                    };
                    let _ = self.history.record_iteration(&record);

                    // Apply backoff for transient failures
                    if consecutive_failures > 1 {
                        let backoff = std::cmp::min(
                            self.config.failure.backoff_base_ms
                                * 2u64.pow(consecutive_failures - 1),
                            self.config.failure.backoff_max_ms,
                        );
                        warn!("Backing off for {}ms", backoff);
                        tokio::time::sleep(std::time::Duration::from_millis(backoff)).await;
                    }
                }
            }
        }

        // Determine final status
        let final_status = match &stop_reason {
            Some(StopReason::ConsecutiveFailures(_)) => SessionStatus::Paused,
            _ => SessionStatus::Completed,
        };

        self.history.set_status(&session_id, &final_status)?;

        if let Some(reason) = &stop_reason {
            info!("Session stopped: {}", reason);
        }

        let outcome = RunOutcome {
            session_id,
            total_iterations: iteration - 1,
            improvements_found,
            baseline_metric,
            final_metric: current_metric,
            best_metric,
            status: final_status,
        };

        self.print_summary(&outcome);
        Ok(outcome)
    }

    /// Run a single iteration of the improvement loop.
    async fn run_iteration(
        &self,
        provider: &dyn Provider,
        session_id: &str,
        iteration: u32,
        targets: &[PathBuf],
        workdir: &PathBuf,
        current_metric: f64,
        best_metric: f64,
    ) -> Result<IterationResult> {
        let iter_start = Instant::now();

        // 1. Read current state
        let current_contents: Vec<(PathBuf, String)> = targets
            .iter()
            .map(|t| {
                let content = std::fs::read_to_string(t)
                    .with_context(|| format!("Failed to read target: {}", t.display()))?;
                Ok((t.clone(), content))
            })
            .collect::<Result<Vec<_>>>()?;

        // 2. Get experiment history
        let history = self.history.get_iterations(session_id, 5)?;

        // 3. Generate hypothesis
        let hypothesis = self
            .hypothesis_gen
            .generate(
                provider,
                targets,
                &current_contents,
                current_metric,
                best_metric,
                &history,
                self.config.limits.max_tokens_per_iter,
            )
            .await
            .context("Hypothesis generation failed")?;

        info!("Hypothesis: {}", hypothesis.description);

        // 4. Create checkpoint
        let checkpoint = self
            .checkpoint_mgr
            .create(iteration, targets)
            .context("Failed to create checkpoint")?;

        // 5. Apply changes
        let mut diffs = Vec::new();
        for (path, new_content) in &hypothesis.changes {
            let old_content = std::fs::read_to_string(path).unwrap_or_default();
            let diff = create_simple_diff(&old_content, new_content, path);
            diffs.push(diff);

            std::fs::write(path, new_content)
                .with_context(|| format!("Failed to write changes to {}", path.display()))?;
        }
        let change_diff = diffs.join("\n");

        // 6. Run evaluation
        let eval_result = match self.evaluator.run(workdir) {
            Ok(result) => result,
            Err(e) => {
                // Evaluation failed — revert and report
                warn!("Evaluation failed, reverting: {}", e);
                self.checkpoint_mgr.revert(&checkpoint, targets)?;
                anyhow::bail!("Evaluation failed: {}", e);
            }
        };

        let new_metric = eval_result.metric;
        let improved = self.config.direction.is_improvement(current_metric, new_metric);

        // 7. Keep or revert
        let kept = if improved {
            info!("Change improved metric: {:.4} -> {:.4}", current_metric, new_metric);
            true
        } else {
            info!(
                "Change did not improve metric: {:.4} -> {:.4}, reverting",
                current_metric, new_metric
            );
            self.checkpoint_mgr.revert(&checkpoint, targets)?;
            false
        };

        let duration_ms = iter_start.elapsed().as_millis() as u64;

        // 8. Record result
        let record = ExperimentRecord {
            id: Uuid::new_v4().to_string(),
            session_id: session_id.to_string(),
            iteration,
            hypothesis: hypothesis.description.clone(),
            change_diff,
            metric_before: current_metric,
            metric_after: new_metric,
            improved,
            kept,
            duration_ms,
            tokens_used: hypothesis.tokens_used,
            error: None,
            timestamp: Utc::now(),
        };
        self.history.record_iteration(&record)?;

        Ok(IterationResult {
            metric_before: current_metric,
            metric_after: new_metric,
            improved,
            kept,
        })
    }

    /// Dry-run: show what would happen without making changes.
    pub async fn plan(&self, provider: &dyn Provider) -> Result<()> {
        let workdir = self.config.effective_workdir();
        let targets: Vec<PathBuf> = self
            .config
            .targets
            .iter()
            .map(|t| {
                if t.is_absolute() {
                    t.clone()
                } else {
                    workdir.join(t)
                }
            })
            .collect();

        println!("=== SIA Plan (Dry Run) ===\n");

        println!("Targets:");
        for t in &targets {
            let exists = if t.exists() { "OK" } else { "MISSING" };
            println!("  {} [{}]", t.display(), exists);
        }

        println!("\nEvaluation: {}", self.config.evaluate_cmd);
        println!("Metric pattern: {}", self.config.metric_pattern);
        println!("Direction: {}", self.config.direction);
        println!("Max iterations: {}", self.config.limits.max_iterations);
        println!("Timeout: {}s", self.config.limits.timeout_seconds);
        println!("LLM: {} ({})", self.config.llm.model, self.config.llm.provider);

        if let Some(goal) = &self.config.goal {
            println!("Goal: {}", goal);
        }

        if !self.config.constraints.is_empty() {
            println!("\nConstraints:");
            for c in &self.config.constraints {
                println!("  - {}", c);
            }
        }

        // Try running the evaluation to show current metric
        println!("\n--- Running baseline evaluation ---");
        match self.evaluator.run(&workdir) {
            Ok(result) => {
                println!("Current metric: {:.4}", result.metric);
                println!("Eval duration: {:.1}s", result.duration.as_secs_f64());
            }
            Err(e) => {
                println!("Evaluation failed: {}", e);
                println!("Fix the evaluation command before running.");
            }
        }

        // Generate one hypothesis to show
        println!("\n--- Generating sample hypothesis ---");
        let current_contents: Vec<(PathBuf, String)> = targets
            .iter()
            .filter_map(|t| {
                std::fs::read_to_string(t)
                    .ok()
                    .map(|c| (t.clone(), c))
            })
            .collect();

        if current_contents.is_empty() {
            println!("No target files could be read.");
            return Ok(());
        }

        match self
            .hypothesis_gen
            .generate(
                provider,
                &targets,
                &current_contents,
                0.0,
                0.0,
                &[],
                self.config.limits.max_tokens_per_iter,
            )
            .await
        {
            Ok(hypothesis) => {
                println!("Sample hypothesis: {}", hypothesis.description);
                println!("Tokens used: {}", hypothesis.tokens_used);
            }
            Err(e) => {
                println!("Hypothesis generation failed: {}", e);
            }
        }

        println!("\n=== Plan complete. Run `sia run` to execute. ===");
        Ok(())
    }

    /// Resume a paused or interrupted session.
    pub async fn resume(
        &self,
        provider: &dyn Provider,
        session_id: &str,
    ) -> Result<RunOutcome> {
        let session = self
            .history
            .get_session(session_id)?
            .with_context(|| format!("Session {} not found", session_id))?;

        if session.status != SessionStatus::Paused && session.status != SessionStatus::Running {
            anyhow::bail!(
                "Session {} has status '{}' and cannot be resumed",
                session_id,
                session.status
            );
        }

        info!(
            "Resuming session {} from iteration {}",
            session_id, session.current_iteration
        );

        self.history
            .set_status(session_id, &SessionStatus::Running)?;

        // Adjust config for remaining iterations
        let remaining = self
            .config
            .limits
            .max_iterations
            .saturating_sub(session.current_iteration);

        if remaining == 0 {
            info!("No iterations remaining");
            self.history
                .set_status(session_id, &SessionStatus::Completed)?;
            return Ok(RunOutcome {
                session_id: session_id.to_string(),
                total_iterations: session.current_iteration,
                improvements_found: 0,
                baseline_metric: session.baseline_metric.unwrap_or(0.0),
                final_metric: session.best_metric.unwrap_or(0.0),
                best_metric: session.best_metric.unwrap_or(0.0),
                status: SessionStatus::Completed,
            });
        }

        // Run the loop with the existing session context
        // (delegates to the same loop logic as `run`)
        self.run(provider).await
    }

    fn print_summary(&self, outcome: &RunOutcome) {
        println!("\n=== SIA Session Complete ===");
        println!("Session:      {}", outcome.session_id);
        println!("Status:       {}", outcome.status);
        println!("Iterations:   {}", outcome.total_iterations);
        println!("Improvements: {}", outcome.improvements_found);
        println!("Baseline:     {:.4}", outcome.baseline_metric);
        println!("Final:        {:.4}", outcome.final_metric);
        println!("Best:         {:.4}", outcome.best_metric);

        let delta = outcome.best_metric - outcome.baseline_metric;
        if delta.abs() > f64::EPSILON {
            let pct = (delta / outcome.baseline_metric.abs().max(f64::EPSILON)) * 100.0;
            println!("Change:       {:+.4} ({:+.1}%)", delta, pct);
        }
    }
}

struct IterationResult {
    metric_before: f64,
    metric_after: f64,
    #[allow(dead_code)]
    improved: bool,
    kept: bool,
}

/// Create a simple unified diff between old and new content.
fn create_simple_diff(old: &str, new: &str, path: &std::path::Path) -> String {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();

    let mut diff = format!("--- a/{}\n+++ b/{}\n", path.display(), path.display());

    // Simple line-by-line diff (not optimal but functional)
    let max_len = old_lines.len().max(new_lines.len());
    let mut in_hunk = false;

    for i in 0..max_len {
        let old_line = old_lines.get(i).copied();
        let new_line = new_lines.get(i).copied();

        match (old_line, new_line) {
            (Some(o), Some(n)) if o == n => {
                if in_hunk {
                    diff.push_str(&format!(" {}\n", o));
                }
            }
            (Some(o), Some(n)) => {
                if !in_hunk {
                    diff.push_str(&format!(
                        "@@ -{},{} +{},{} @@\n",
                        i + 1,
                        old_lines.len().saturating_sub(i),
                        i + 1,
                        new_lines.len().saturating_sub(i)
                    ));
                    in_hunk = true;
                }
                diff.push_str(&format!("-{}\n", o));
                diff.push_str(&format!("+{}\n", n));
            }
            (Some(o), None) => {
                if !in_hunk {
                    diff.push_str(&format!("@@ -{} @@\n", i + 1));
                    in_hunk = true;
                }
                diff.push_str(&format!("-{}\n", o));
            }
            (None, Some(n)) => {
                if !in_hunk {
                    diff.push_str(&format!("@@ +{} @@\n", i + 1));
                    in_hunk = true;
                }
                diff.push_str(&format!("+{}\n", n));
            }
            (None, None) => {}
        }
    }

    diff
}
