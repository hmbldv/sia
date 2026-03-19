//! Multi-target coordination for SIA
//!
//! Level 3: Coordinated changes across multiple files

use anyhow::{bail, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How to coordinate changes across multiple targets
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CoordinationMode {
    /// Each file optimized independently
    Independent,
    /// All files change together or none (atomic)
    Atomic,
    /// Changes propagate in dependency order
    Cascading,
}

impl Default for CoordinationMode {
    fn default() -> Self {
        Self::Independent
    }
}

impl CoordinationMode {
    pub fn from_str(s: &str) -> Result<Self> {
        match s.to_lowercase().as_str() {
            "independent" => Ok(Self::Independent),
            "atomic" => Ok(Self::Atomic),
            "cascading" => Ok(Self::Cascading),
            _ => bail!("Unknown coordination mode: {}", s),
        }
    }
}

/// Dependency graph for cascading mode
#[derive(Debug, Clone, Default)]
pub struct DependencyGraph {
    /// Maps file -> files it depends on
    dependencies: HashMap<PathBuf, Vec<PathBuf>>,
    /// Maps file -> files that depend on it
    dependents: HashMap<PathBuf, Vec<PathBuf>>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a dependency: `from` depends on `to`
    pub fn add_dependency(&mut self, from: PathBuf, to: PathBuf) {
        self.dependencies
            .entry(from.clone())
            .or_default()
            .push(to.clone());
        self.dependents.entry(to).or_default().push(from);
    }

    /// Get topological order for processing
    pub fn topological_order(&self, targets: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let mut result = Vec::new();
        let mut visited = std::collections::HashSet::new();
        let mut in_progress = std::collections::HashSet::new();

        fn visit(
            node: &PathBuf,
            deps: &HashMap<PathBuf, Vec<PathBuf>>,
            visited: &mut std::collections::HashSet<PathBuf>,
            in_progress: &mut std::collections::HashSet<PathBuf>,
            result: &mut Vec<PathBuf>,
        ) -> Result<()> {
            if in_progress.contains(node) {
                bail!("Circular dependency detected involving {:?}", node);
            }
            if visited.contains(node) {
                return Ok(());
            }

            in_progress.insert(node.clone());

            if let Some(node_deps) = deps.get(node) {
                for dep in node_deps {
                    visit(dep, deps, visited, in_progress, result)?;
                }
            }

            in_progress.remove(node);
            visited.insert(node.clone());
            result.push(node.clone());

            Ok(())
        }

        for target in targets {
            visit(
                target,
                &self.dependencies,
                &mut visited,
                &mut in_progress,
                &mut result,
            )?;
        }

        Ok(result)
    }

    /// Get files that might be affected by changes to a file
    pub fn get_affected(&self, changed: &Path) -> Vec<PathBuf> {
        let mut affected = Vec::new();
        let mut queue = vec![changed.to_path_buf()];

        while let Some(current) = queue.pop() {
            if let Some(deps) = self.dependents.get(&current) {
                for dep in deps {
                    if !affected.contains(dep) {
                        affected.push(dep.clone());
                        queue.push(dep.clone());
                    }
                }
            }
        }

        affected
    }
}

/// Multi-target experiment configuration
#[derive(Debug, Clone)]
pub struct MultiTargetConfig {
    pub targets: Vec<PathBuf>,
    pub coordination: CoordinationMode,
    pub dependency_graph: Option<DependencyGraph>,
}

impl MultiTargetConfig {
    pub fn new(targets: Vec<PathBuf>) -> Self {
        Self {
            targets,
            coordination: CoordinationMode::default(),
            dependency_graph: None,
        }
    }

    pub fn with_coordination(mut self, mode: CoordinationMode) -> Self {
        self.coordination = mode;
        self
    }

    pub fn with_dependencies(mut self, graph: DependencyGraph) -> Self {
        self.dependency_graph = Some(graph);
        self
    }

    /// Expand glob patterns in targets
    pub fn expand_globs(&mut self) -> Result<()> {
        let mut expanded = Vec::new();

        for target in &self.targets {
            let pattern = target.to_string_lossy();
            if pattern.contains('*') || pattern.contains('?') {
                for entry in glob::glob(&pattern)? {
                    expanded.push(entry?);
                }
            } else {
                expanded.push(target.clone());
            }
        }

        self.targets = expanded;
        Ok(())
    }

    /// Get processing order based on coordination mode
    pub fn get_processing_order(&self) -> Result<Vec<PathBuf>> {
        match self.coordination {
            CoordinationMode::Independent | CoordinationMode::Atomic => {
                Ok(self.targets.clone())
            }
            CoordinationMode::Cascading => {
                if let Some(ref graph) = self.dependency_graph {
                    graph.topological_order(&self.targets)
                } else {
                    Ok(self.targets.clone())
                }
            }
        }
    }
}

/// Result of a multi-target experiment
#[derive(Debug, Clone)]
pub struct MultiTargetResult {
    pub target_results: HashMap<PathBuf, TargetResult>,
    pub overall_success: bool,
    pub coordination_mode: CoordinationMode,
}

#[derive(Debug, Clone)]
pub struct TargetResult {
    pub baseline_metric: f64,
    pub final_metric: f64,
    pub iterations: u32,
    pub improvements: u32,
    pub success: bool,
}

impl MultiTargetResult {
    pub fn new(mode: CoordinationMode) -> Self {
        Self {
            target_results: HashMap::new(),
            overall_success: true,
            coordination_mode: mode,
        }
    }

    pub fn add_result(&mut self, target: PathBuf, result: TargetResult) {
        if !result.success {
            self.overall_success = false;
        }
        self.target_results.insert(target, result);
    }

    pub fn total_improvement(&self) -> f64 {
        self.target_results
            .values()
            .map(|r| r.final_metric - r.baseline_metric)
            .sum()
    }

    pub fn average_improvement_percent(&self) -> f64 {
        if self.target_results.is_empty() {
            return 0.0;
        }

        let total_percent: f64 = self
            .target_results
            .values()
            .map(|r| {
                if r.baseline_metric != 0.0 {
                    (r.final_metric - r.baseline_metric) / r.baseline_metric * 100.0
                } else {
                    0.0
                }
            })
            .sum();

        total_percent / self.target_results.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_topological_order() {
        let mut graph = DependencyGraph::new();
        graph.add_dependency(PathBuf::from("a.rs"), PathBuf::from("b.rs"));
        graph.add_dependency(PathBuf::from("b.rs"), PathBuf::from("c.rs"));

        let targets = vec![
            PathBuf::from("a.rs"),
            PathBuf::from("b.rs"),
            PathBuf::from("c.rs"),
        ];

        let order = graph.topological_order(&targets).unwrap();
        assert_eq!(order, vec![
            PathBuf::from("c.rs"),
            PathBuf::from("b.rs"),
            PathBuf::from("a.rs"),
        ]);
    }

    #[test]
    fn test_circular_dependency_detection() {
        let mut graph = DependencyGraph::new();
        graph.add_dependency(PathBuf::from("a.rs"), PathBuf::from("b.rs"));
        graph.add_dependency(PathBuf::from("b.rs"), PathBuf::from("a.rs"));

        let targets = vec![PathBuf::from("a.rs")];
        assert!(graph.topological_order(&targets).is_err());
    }

    #[test]
    fn test_get_affected() {
        let mut graph = DependencyGraph::new();
        graph.add_dependency(PathBuf::from("b.rs"), PathBuf::from("a.rs"));
        graph.add_dependency(PathBuf::from("c.rs"), PathBuf::from("a.rs"));

        let affected = graph.get_affected(Path::new("a.rs"));
        assert!(affected.contains(&PathBuf::from("b.rs")));
        assert!(affected.contains(&PathBuf::from("c.rs")));
    }
}
