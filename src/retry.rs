//! Retry logic with exponential backoff for SIA
//! 
//! Level 2: Robustness - handles transient failures gracefully

use std::time::Duration;
use tokio::time::sleep;
use tracing::{info, warn};

/// Configuration for retry behavior
#[derive(Debug, Clone)]
pub struct RetryConfig {
    /// Maximum number of retry attempts
    pub max_attempts: u32,
    /// Initial delay between retries
    pub initial_delay: Duration,
    /// Maximum delay between retries
    pub max_delay: Duration,
    /// Multiplier for exponential backoff
    pub backoff_multiplier: f64,
    /// Add jitter to prevent thundering herd
    pub jitter: bool,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(30),
            backoff_multiplier: 2.0,
            jitter: true,
        }
    }
}

/// Result of a retry operation
#[derive(Debug)]
pub enum RetryResult<T, E> {
    Success(T),
    Failed { attempts: u32, last_error: E },
}

impl<T, E> RetryResult<T, E> {
    pub fn ok(self) -> Option<T> {
        match self {
            Self::Success(v) => Some(v),
            Self::Failed { .. } => None,
        }
    }
    
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Success(_))
    }
}

/// Retry an async operation with exponential backoff
pub async fn retry_with_backoff<F, Fut, T, E>(
    config: &RetryConfig,
    operation_name: &str,
    mut operation: F,
) -> RetryResult<T, E>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
    E: std::fmt::Display,
{
    let mut attempts = 0;
    let mut delay = config.initial_delay;
    let mut last_error: Option<E> = None;
    
    while attempts < config.max_attempts {
        attempts += 1;
        
        match operation().await {
            Ok(result) => {
                if attempts > 1 {
                    info!("{} succeeded on attempt {}", operation_name, attempts);
                }
                return RetryResult::Success(result);
            }
            Err(e) => {
                warn!(
                    "{} failed (attempt {}/{}): {}",
                    operation_name, attempts, config.max_attempts, e
                );
                last_error = Some(e);
                
                if attempts < config.max_attempts {
                    let actual_delay = if config.jitter {
                        add_jitter(delay)
                    } else {
                        delay
                    };
                    
                    info!("Retrying {} in {:?}", operation_name, actual_delay);
                    sleep(actual_delay).await;
                    
                    // Exponential backoff
                    delay = Duration::from_secs_f64(
                        (delay.as_secs_f64() * config.backoff_multiplier)
                            .min(config.max_delay.as_secs_f64())
                    );
                }
            }
        }
    }
    
    RetryResult::Failed {
        attempts,
        last_error: last_error.unwrap(),
    }
}

/// Add random jitter to a duration (±25%)
fn add_jitter(duration: Duration) -> Duration {
    use std::time::SystemTime;
    
    // Simple pseudo-random based on current time
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    
    let jitter_factor = 0.75 + (nanos % 500) as f64 / 1000.0; // 0.75 to 1.25
    Duration::from_secs_f64(duration.as_secs_f64() * jitter_factor)
}

/// Strategy for handling hypothesis generation failures
#[derive(Debug, Clone)]
pub struct HypothesisRetryStrategy {
    /// Base retry config
    pub base_config: RetryConfig,
    /// Temperature adjustments per retry
    pub temperature_adjustments: Vec<f32>,
    /// Prompt simplification levels
    pub simplification_levels: Vec<SimplificationLevel>,
}

#[derive(Debug, Clone, Copy)]
pub enum SimplificationLevel {
    /// Use full context
    Full,
    /// Remove experiment history
    NoHistory,
    /// Minimal prompt
    Minimal,
}

impl Default for HypothesisRetryStrategy {
    fn default() -> Self {
        Self {
            base_config: RetryConfig {
                max_attempts: 4,
                initial_delay: Duration::from_millis(500),
                max_delay: Duration::from_secs(10),
                backoff_multiplier: 2.0,
                jitter: true,
            },
            temperature_adjustments: vec![0.7, 0.9, 0.5, 1.0],
            simplification_levels: vec![
                SimplificationLevel::Full,
                SimplificationLevel::Full,
                SimplificationLevel::NoHistory,
                SimplificationLevel::Minimal,
            ],
        }
    }
}

impl HypothesisRetryStrategy {
    pub fn get_temperature(&self, attempt: u32) -> f32 {
        self.temperature_adjustments
            .get(attempt as usize)
            .copied()
            .unwrap_or(0.7)
    }
    
    pub fn get_simplification(&self, attempt: u32) -> SimplificationLevel {
        self.simplification_levels
            .get(attempt as usize)
            .copied()
            .unwrap_or(SimplificationLevel::Full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    #[tokio::test]
    async fn test_retry_success_first_try() {
        let config = RetryConfig::default();
        let mut counter = 0;
        
        let result: RetryResult<i32, &str> = retry_with_backoff(
            &config,
            "test_op",
            || {
                counter += 1;
                async { Ok(42) }
            },
        ).await;
        
        assert!(result.is_success());
        assert_eq!(result.ok(), Some(42));
        assert_eq!(counter, 1);
    }
    
    #[tokio::test]
    async fn test_retry_success_after_failures() {
        let config = RetryConfig {
            max_attempts: 3,
            initial_delay: Duration::from_millis(10),
            ..Default::default()
        };
        let mut counter = 0;
        
        let result: RetryResult<i32, &str> = retry_with_backoff(
            &config,
            "test_op",
            || {
                counter += 1;
                async move {
                    if counter < 3 {
                        Err("not yet")
                    } else {
                        Ok(42)
                    }
                }
            },
        ).await;
        
        assert!(result.is_success());
        assert_eq!(counter, 3);
    }
}
