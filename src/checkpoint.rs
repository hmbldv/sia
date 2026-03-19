use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use git2::{Repository, Signature};
use tracing::{debug, info, warn};

use crate::config::CheckpointStrategy;

/// Identifier for a checkpoint.
#[derive(Debug, Clone)]
pub enum CheckpointId {
    /// A git commit hash.
    Git(String),
    /// A file backup path.
    File(PathBuf),
}

impl std::fmt::Display for CheckpointId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CheckpointId::Git(hash) => write!(f, "git:{}", &hash[..8.min(hash.len())]),
            CheckpointId::File(path) => write!(f, "file:{}", path.display()),
        }
    }
}

/// Manages checkpointing for experiment iterations.
pub struct CheckpointManager {
    workdir: PathBuf,
    strategy: ResolvedStrategy,
    checkpoint_dir: PathBuf,
}

#[derive(Debug)]
enum ResolvedStrategy {
    Git,
    FileCopy,
}

impl CheckpointManager {
    /// Create a new checkpoint manager.
    pub fn new(workdir: &Path, strategy: &CheckpointStrategy) -> Result<Self> {
        let resolved = match strategy {
            CheckpointStrategy::Git => {
                if Repository::open(workdir).is_ok() {
                    ResolvedStrategy::Git
                } else {
                    bail!("Git strategy requested but {} is not a git repository", workdir.display());
                }
            }
            CheckpointStrategy::File => ResolvedStrategy::FileCopy,
            CheckpointStrategy::Auto => {
                if Repository::open(workdir).is_ok() {
                    debug!("Auto-detected git repository at {}", workdir.display());
                    ResolvedStrategy::Git
                } else {
                    debug!("No git repository found, using file copy strategy");
                    ResolvedStrategy::FileCopy
                }
            }
        };

        let checkpoint_dir = workdir.join(".sia").join("checkpoints");
        if matches!(resolved, ResolvedStrategy::FileCopy) {
            fs::create_dir_all(&checkpoint_dir)
                .context("Failed to create checkpoint directory")?;
        }

        info!("Checkpoint strategy: {:?}", resolved);

        Ok(Self {
            workdir: workdir.to_path_buf(),
            strategy: resolved,
            checkpoint_dir,
        })
    }

    /// Create a checkpoint before applying a change.
    pub fn create(&self, iteration: u32, targets: &[PathBuf]) -> Result<CheckpointId> {
        match &self.strategy {
            ResolvedStrategy::Git => self.create_git_checkpoint(iteration, targets),
            ResolvedStrategy::FileCopy => self.create_file_checkpoint(iteration, targets),
        }
    }

    /// Revert to a checkpoint (change was bad).
    pub fn revert(&self, id: &CheckpointId, targets: &[PathBuf]) -> Result<()> {
        match id {
            CheckpointId::Git(commit_hash) => self.revert_git(commit_hash),
            CheckpointId::File(backup_dir) => self.revert_file(backup_dir, targets),
        }
    }

    /// Get the current HEAD commit hash (git only).
    pub fn current_head(&self) -> Result<Option<String>> {
        match &self.strategy {
            ResolvedStrategy::Git => {
                let repo = Repository::open(&self.workdir)?;
                let head = repo.head()?;
                let commit = head.peel_to_commit()?;
                Ok(Some(commit.id().to_string()))
            }
            ResolvedStrategy::FileCopy => Ok(None),
        }
    }

    fn create_git_checkpoint(&self, iteration: u32, targets: &[PathBuf]) -> Result<CheckpointId> {
        let repo = Repository::open(&self.workdir)
            .context("Failed to open git repository")?;

        let mut index = repo.index()?;

        // Stage target files
        for target in targets {
            let relative = target
                .strip_prefix(&self.workdir)
                .unwrap_or(target);
            index.add_path(relative)
                .with_context(|| format!("Failed to stage {}", relative.display()))?;
        }
        index.write()?;

        let tree_id = index.write_tree()?;
        let tree = repo.find_tree(tree_id)?;

        let sig = Signature::now("sia", "sia@localhost")
            .context("Failed to create git signature")?;

        let parent = repo.head().ok().and_then(|h| h.peel_to_commit().ok());
        let parents: Vec<&git2::Commit> = parent.iter().collect();

        let msg = format!("sia: checkpoint iter {}", iteration);
        let commit_id = repo.commit(Some("HEAD"), &sig, &sig, &msg, &tree, &parents)
            .context("Failed to create checkpoint commit")?;

        let hash = commit_id.to_string();
        info!("Created git checkpoint: {} (iter {})", &hash[..8], iteration);
        Ok(CheckpointId::Git(hash))
    }

    fn create_file_checkpoint(&self, iteration: u32, targets: &[PathBuf]) -> Result<CheckpointId> {
        let backup_dir = self.checkpoint_dir.join(format!("iter_{}", iteration));
        fs::create_dir_all(&backup_dir)?;

        for target in targets {
            if target.exists() {
                let filename = target
                    .file_name()
                    .context("Target has no filename")?;
                let dest = backup_dir.join(filename);
                fs::copy(target, &dest)
                    .with_context(|| format!("Failed to backup {}", target.display()))?;
                debug!("Backed up {} -> {}", target.display(), dest.display());
            } else {
                warn!("Target {} does not exist, skipping backup", target.display());
            }
        }

        info!("Created file checkpoint at {}", backup_dir.display());
        Ok(CheckpointId::File(backup_dir))
    }

    fn revert_git(&self, commit_hash: &str) -> Result<()> {
        let repo = Repository::open(&self.workdir)
            .context("Failed to open git repository")?;

        let oid = git2::Oid::from_str(commit_hash)
            .context("Invalid commit hash")?;
        let commit = repo.find_commit(oid)
            .context("Checkpoint commit not found")?;

        // Reset HEAD to the checkpoint commit
        repo.reset(commit.as_object(), git2::ResetType::Hard, None)
            .context("Failed to reset to checkpoint")?;

        info!("Reverted to git checkpoint: {}", &commit_hash[..8]);
        Ok(())
    }

    fn revert_file(&self, backup_dir: &Path, targets: &[PathBuf]) -> Result<()> {
        for target in targets {
            let filename = target
                .file_name()
                .context("Target has no filename")?;
            let backup = backup_dir.join(filename);
            if backup.exists() {
                fs::copy(&backup, target)
                    .with_context(|| format!("Failed to restore {}", target.display()))?;
                debug!("Restored {} from {}", target.display(), backup.display());
            }
        }

        info!("Reverted to file checkpoint: {}", backup_dir.display());
        Ok(())
    }
}
