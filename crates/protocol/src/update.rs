//! Per-launch coordination with the native release supervisor.
use std::{fs, io, path::PathBuf};

pub const CAPABILITY: &str = "x-ergent-idle-update";

#[derive(Default)]
pub struct UpdateControl(Option<PathBuf>);

impl UpdateControl {
    pub fn new(directory: Option<PathBuf>) -> Self {
        Self(directory)
    }

    pub fn requested(&self) -> bool {
        self.0.as_ref().is_some_and(|dir| {
            fs::read_to_string(dir.join("request")).ok().as_deref()
                == Some(&std::process::id().to_string())
        })
    }

    pub fn trial_starting(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|dir| dir.join("trial").is_file() && !dir.join("ready").is_file())
    }

    pub fn mark(&self, name: &str) -> io::Result<()> {
        if let Some(dir) = &self.0 {
            let temp = dir.join(format!("{name}.tmp"));
            fs::write(&temp, std::process::id().to_string())?;
            fs::rename(temp, dir.join(name))?;
        }
        Ok(())
    }
}
