//! Change validation and artifact stripping for SIA
//! 
//! Level 2: Robustness - handles common LLM output issues

use std::path::Path;
use regex::Regex;
use anyhow::{Result, bail};

/// File types we can validate
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileType {
    Markdown,
    Python,
    Rust,
    Go,
    Shell,
    Yaml,
    Json,
    Unknown,
}

impl FileType {
    pub fn from_path(path: &Path) -> Self {
        match path.extension().and_then(|e| e.to_str()) {
            Some("md") => Self::Markdown,
            Some("py") => Self::Python,
            Some("rs") => Self::Rust,
            Some("go") => Self::Go,
            Some("sh") | Some("bash") => Self::Shell,
            Some("yaml") | Some("yml") => Self::Yaml,
            Some("json") => Self::Json,
            _ => Self::Unknown,
        }
    }
}

/// Validates and cleans LLM-generated changes
pub struct ChangeValidator {
    strip_markdown_fences: bool,
    strip_trailing_whitespace: bool,
    ensure_final_newline: bool,
}

impl Default for ChangeValidator {
    fn default() -> Self {
        Self {
            strip_markdown_fences: true,
            strip_trailing_whitespace: true,
            ensure_final_newline: true,
        }
    }
}

impl ChangeValidator {
    pub fn new() -> Self {
        Self::default()
    }
    
    /// Strip common LLM artifacts from generated content
    pub fn strip_artifacts(&self, content: &str) -> String {
        let mut result = content.to_string();
        
        if self.strip_markdown_fences {
            result = self.strip_fences(&result);
        }
        
        if self.strip_trailing_whitespace {
            result = result.lines()
                .map(|line| line.trim_end())
                .collect::<Vec<_>>()
                .join("\n");
        }
        
        if self.ensure_final_newline && !result.ends_with('\n') {
            result.push('\n');
        }
        
        result
    }
    
    /// Remove markdown code fences that LLMs often add
    fn strip_fences(&self, content: &str) -> String {
        let fence_pattern = Regex::new(r"^```[\w]*\n?").unwrap();
        let end_fence = Regex::new(r"\n?```\s*$").unwrap();
        
        let mut result = content.to_string();
        
        // Strip opening fence
        if let Some(m) = fence_pattern.find(&result) {
            result = result[m.end()..].to_string();
        }
        
        // Strip closing fence
        if let Some(m) = end_fence.find(&result) {
            result = result[..m.start()].to_string();
        }
        
        // Handle case where entire content is wrapped
        let triple_fence = Regex::new(r"```[\w]*\n([\s\S]*?)\n```").unwrap();
        if let Some(caps) = triple_fence.captures(&result) {
            if let Some(inner) = caps.get(1) {
                // Only unwrap if the fence wraps the whole content
                let inner_str = inner.as_str();
                if inner_str.len() > result.len() / 2 {
                    result = inner_str.to_string();
                }
            }
        }
        
        result
    }
    
    /// Validate syntax based on file type
    pub fn validate_syntax(&self, content: &str, file_type: FileType) -> Result<()> {
        match file_type {
            FileType::Json => {
                serde_json::from_str::<serde_json::Value>(content)
                    .map_err(|e| anyhow::anyhow!("Invalid JSON: {}", e))?;
            }
            FileType::Yaml => {
                serde_yaml::from_str::<serde_yaml::Value>(content)
                    .map_err(|e| anyhow::anyhow!("Invalid YAML: {}", e))?;
            }
            FileType::Markdown => {
                // Basic checks for markdown
                if content.trim().is_empty() {
                    bail!("Empty markdown file");
                }
            }
            FileType::Python => {
                // Check for obvious syntax issues
                self.check_balanced_delimiters(content, '(', ')')?;
                self.check_balanced_delimiters(content, '[', ']')?;
                self.check_balanced_delimiters(content, '{', '}')?;
            }
            FileType::Rust => {
                self.check_balanced_delimiters(content, '(', ')')?;
                self.check_balanced_delimiters(content, '[', ']')?;
                self.check_balanced_delimiters(content, '{', '}')?;
                self.check_balanced_delimiters(content, '<', '>')?;
            }
            FileType::Shell => {
                // Check for unclosed quotes
                self.check_balanced_quotes(content)?;
            }
            _ => {
                // No validation for unknown types
            }
        }
        Ok(())
    }
    
    fn check_balanced_delimiters(&self, content: &str, open: char, close: char) -> Result<()> {
        let mut depth = 0i32;
        let mut in_string = false;
        let mut string_char = '"';
        let mut prev_char = ' ';
        
        for c in content.chars() {
            if !in_string {
                if c == '"' || c == '\'' {
                    in_string = true;
                    string_char = c;
                } else if c == open {
                    depth += 1;
                } else if c == close {
                    depth -= 1;
                    if depth < 0 {
                        bail!("Unmatched '{}' found", close);
                    }
                }
            } else if c == string_char && prev_char != '\\' {
                in_string = false;
            }
            prev_char = c;
        }
        
        if depth != 0 {
            bail!("Unbalanced '{}' and '{}': depth {}", open, close, depth);
        }
        Ok(())
    }
    
    fn check_balanced_quotes(&self, content: &str) -> Result<()> {
        let mut in_single = false;
        let mut in_double = false;
        let mut prev_char = ' ';
        
        for c in content.chars() {
            if c == '\'' && !in_double && prev_char != '\\' {
                in_single = !in_single;
            } else if c == '"' && !in_single && prev_char != '\\' {
                in_double = !in_double;
            }
            prev_char = c;
        }
        
        if in_single {
            bail!("Unclosed single quote");
        }
        if in_double {
            bail!("Unclosed double quote");
        }
        Ok(())
    }
    
    /// Detect potential regressions between old and new content
    pub fn detect_regressions(&self, old: &str, new: &str) -> Vec<Regression> {
        let mut regressions = Vec::new();
        
        // Check for significant size reduction (might indicate truncation)
        let old_len = old.len();
        let new_len = new.len();
        if new_len < old_len / 2 {
            regressions.push(Regression::SignificantSizeReduction {
                old_size: old_len,
                new_size: new_len,
            });
        }
        
        // Check for removed key sections in markdown
        let old_headers: Vec<_> = old.lines()
            .filter(|l| l.starts_with('#'))
            .collect();
        let new_headers: Vec<_> = new.lines()
            .filter(|l| l.starts_with('#'))
            .collect();
        
        for header in &old_headers {
            if !new_headers.iter().any(|h| h.contains(&header[1..].trim().to_lowercase().as_str())) {
                regressions.push(Regression::RemovedSection {
                    section: header.to_string(),
                });
            }
        }
        
        // Check for removed important keywords
        let important_keywords = ["must", "never", "always", "required", "important", "security", "safety"];
        for keyword in important_keywords {
            let old_count = old.to_lowercase().matches(keyword).count();
            let new_count = new.to_lowercase().matches(keyword).count();
            if old_count > 0 && new_count == 0 {
                regressions.push(Regression::RemovedKeyword {
                    keyword: keyword.to_string(),
                });
            }
        }
        
        regressions
    }
}

/// Types of regressions we can detect
#[derive(Debug, Clone)]
pub enum Regression {
    SignificantSizeReduction { old_size: usize, new_size: usize },
    RemovedSection { section: String },
    RemovedKeyword { keyword: String },
}

impl std::fmt::Display for Regression {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SignificantSizeReduction { old_size, new_size } => {
                write!(f, "Size reduced from {} to {} bytes ({}%)", 
                    old_size, new_size, new_size * 100 / old_size)
            }
            Self::RemovedSection { section } => {
                write!(f, "Removed section: {}", section)
            }
            Self::RemovedKeyword { keyword } => {
                write!(f, "Removed important keyword: '{}'", keyword)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    
    #[test]
    fn test_strip_markdown_fences() {
        let validator = ChangeValidator::new();
        
        let input = "```python\nprint('hello')\n```";
        let expected = "print('hello')\n";
        assert_eq!(validator.strip_artifacts(input), expected);
        
        let input2 = "```\nsome content\n```";
        let expected2 = "some content\n";
        assert_eq!(validator.strip_artifacts(input2), expected2);
    }
    
    #[test]
    fn test_balanced_delimiters() {
        let validator = ChangeValidator::new();
        
        assert!(validator.check_balanced_delimiters("(())", '(', ')').is_ok());
        assert!(validator.check_balanced_delimiters("(()", '(', ')').is_err());
        assert!(validator.check_balanced_delimiters("\"(\"", '(', ')').is_ok()); // In string
    }
    
    #[test]
    fn test_detect_regressions() {
        let validator = ChangeValidator::new();
        
        let old = "# Important\n\nYou must always be helpful.\n\n## Safety\n\nNever do X.";
        let new = "# Important\n\nBe helpful.";
        
        let regressions = validator.detect_regressions(old, new);
        assert!(!regressions.is_empty());
    }
}
