pub mod anthropic;
pub mod ollama;
pub mod openai;

use anyhow::Result;
use async_trait::async_trait;

use crate::config::{LlmConfig, ProviderKind};

/// A response from the LLM provider.
#[derive(Debug, Clone)]
pub struct LlmResponse {
    /// The generated text content.
    pub content: String,
    /// Tokens used for the input/prompt.
    pub input_tokens: u32,
    /// Tokens used for the output/completion.
    pub output_tokens: u32,
}

impl LlmResponse {
    pub fn total_tokens(&self) -> u32 {
        self.input_tokens + self.output_tokens
    }
}

/// Trait for LLM providers that generate hypothesis text.
#[async_trait]
pub trait Provider: Send + Sync {
    /// Send a prompt to the LLM and get a response.
    async fn complete(&self, prompt: &str, max_tokens: u32) -> Result<LlmResponse>;

    /// Provider name for logging.
    fn name(&self) -> &str;
}

/// Create a provider from configuration.
pub fn create_provider(config: &LlmConfig) -> Result<Box<dyn Provider>> {
    match config.provider {
        ProviderKind::Anthropic => {
            let p = anthropic::AnthropicProvider::new(config)?;
            Ok(Box::new(p))
        }
        ProviderKind::OpenAI => {
            let p = openai::OpenAIProvider::new(config)?;
            Ok(Box::new(p))
        }
        ProviderKind::Ollama => {
            let p = ollama::OllamaProvider::new(config)?;
            Ok(Box::new(p))
        }
    }
}
