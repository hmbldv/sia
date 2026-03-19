//! SIA - Self-Improving Agents
//!
//! A library for running autonomous improvement experiments on any measurable artifact.

pub mod checkpoint;
pub mod config;
pub mod engine;
pub mod evaluator;
pub mod history;
pub mod hypothesis;
pub mod providers;

// Level 2: Robustness modules
pub mod output;
pub mod retry;
pub mod security;
pub mod validator;

pub use checkpoint::CheckpointManager;
pub use config::{Direction, ResourceLimits, SiaConfig};
pub use engine::Engine;
pub use evaluator::Evaluator;
pub use history::{ExperimentRecord, SessionRecord};
pub use hypothesis::HypothesisGenerator;
pub use output::{EvalOutput, HypothesisOutput, OutputFormat};
pub use retry::{retry_with_backoff, HypothesisRetryStrategy, RetryConfig};
pub use security::{SecurityAuditResult, SecurityChecker};
pub use validator::{ChangeValidator, FileType, Regression};

// Level 3: Multi-target coordination
pub mod multi_target;

pub use multi_target::{
    CoordinationMode, DependencyGraph, MultiTargetConfig, MultiTargetResult, TargetResult,
};
