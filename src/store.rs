use anyhow::{Context, Result};
use rhizome::lock::{FileLock, LockMode};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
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
        self.store_root.join("state/scratchpad")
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
        fs::create_dir_all(self.locks_dir())?;
        let lock_path = self.locks_dir().join("todos.lock");
        let _lock = FileLock::acquire(&lock_path, LockMode::Exclusive, Duration::from_secs(5))
            .context("failed to acquire todos lock")?;
        f()
    }
}

pub fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .context("target path has no parent directory")?;
    fs::create_dir_all(parent)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp_path = parent.join(format!(".humus-tmp-{}-{nanos}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp_path, path)?;
    Ok(())
}
