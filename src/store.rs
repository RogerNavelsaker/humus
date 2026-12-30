use anyhow::{Context, Result};
use rhizome::lock::{FileLock, LockMode};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct StorePaths {
    pub store_root: PathBuf,
    pub state_root: PathBuf,
}

impl StorePaths {
    pub fn resolve() -> Result<Self> {
        let store_root = if let Some(val) = env::var_os("HUMUS_HOME").filter(|v| !v.is_empty()) {
            PathBuf::from(val)
        } else if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            PathBuf::from(xdg).join("humus")
        } else {
            let home = env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .context("HOME environment variable is not set")?;
            PathBuf::from(home).join(".local/share/humus")
        };

        let state_root =
            if let Some(val) = env::var_os("HUMUS_STATE_HOME").filter(|v| !v.is_empty()) {
                PathBuf::from(val)
            } else if let Some(xdg) = env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
                PathBuf::from(xdg).join("humus")
            } else {
                let home = env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .context("HOME environment variable is not set")?;
                PathBuf::from(home).join(".local/state/humus")
            };

        Ok(Self {
            store_root,
            state_root,
        })
    }

    pub fn locks_dir(&self) -> PathBuf {
        self.state_root.join("locks")
    }

    pub fn todos_path(&self) -> PathBuf {
        self.store_root.join("state/todos.jsonl")
    }

    pub fn scratchpad_dir(&self) -> PathBuf {
        self.state_root.join("scratchpad")
    }

    pub fn jobs_dir(&self) -> PathBuf {
        self.state_root.join("jobs")
    }

    pub fn overflow_dir(&self) -> PathBuf {
        self.state_root.join("overflow")
    }

    pub fn evidence_dir(&self) -> PathBuf {
        self.state_root.join("evidence")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.state_root.join("logs")
    }

    pub fn knowledge_dir(&self) -> PathBuf {
        self.store_root.join("knowledge")
    }

    pub fn distilled_dir(&self) -> PathBuf {
        self.store_root.join("knowledge/distilled")
    }

    pub fn with_todos_lock<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce() -> Result<R>,
    {
        self.with_todos_lock_mode(LockMode::Exclusive, f)
    }

    pub fn with_todos_lock_shared<F, R>(&self, f: F) -> Result<R>
    where
        F: FnOnce() -> Result<R>,
    {
        self.with_todos_lock_mode(LockMode::Shared, f)
    }

    fn with_todos_lock_mode<F, R>(&self, mode: LockMode, f: F) -> Result<R>
    where
        F: FnOnce() -> Result<R>,
    {
        fs::create_dir_all(self.locks_dir())?;
        let lock_path = self.locks_dir().join("todos.lock");
        let _lock = FileLock::acquire(&lock_path, mode, Duration::from_secs(5))
            .context("failed to acquire todos lock")?;
        f()
    }
}
