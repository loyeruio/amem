use anyhow::{ensure, Context, Result};
use std::fs;
use std::path::Path;
use std::process::Command;

pub(super) struct WikiRepository<'a> {
    root: &'a Path,
}

impl<'a> WikiRepository<'a> {
    pub fn open(root: &'a Path, enabled: bool) -> Result<Option<Self>> {
        if !enabled {
            return Ok(None);
        }
        fs::create_dir_all(root)?;
        let repository = Self { root };
        if !root.join(".git").exists() {
            let result = repository
                .command()
                .args(["init", "--quiet", "--template="])
                .output()
                .context("run Git for local Wiki history")?;
            ensure!(
                result.status.success(),
                "could not initialize local Wiki history"
            );
        }
        let prefix = repository
            .command()
            .args(["rev-parse", "--show-prefix"])
            .output()?;
        ensure!(
            prefix.status.success() && String::from_utf8_lossy(&prefix.stdout).trim().is_empty(),
            "Wiki history requires a repository rooted in the Wiki directory"
        );
        Ok(Some(repository))
    }

    pub fn snapshot(&self, path: &Path, message: &str) -> Result<()> {
        if !path.is_file() {
            return Ok(());
        }
        let relative = path
            .strip_prefix(self.root)
            .context("Wiki page is outside its repository")?;
        let staged = self.command().args(["add", "--"]).arg(relative).output()?;
        ensure!(staged.status.success(), "could not stage local Wiki page");
        let difference = self
            .command()
            .args(["diff", "--cached", "--quiet", "--"])
            .arg(relative)
            .status()?;
        if difference.success() {
            return Ok(());
        }
        ensure!(
            difference.code() == Some(1),
            "could not compare local Wiki page"
        );
        let committed = self
            .command()
            .args(["commit", "--quiet", "--only", "-m", message, "--"])
            .arg(relative)
            .output()?;
        ensure!(
            committed.status.success(),
            "could not commit local Wiki revision"
        );
        Ok(())
    }

    fn command(&self) -> Command {
        let mut git = Command::new("git");
        git.current_dir(self.root).args([
            "-c",
            "user.name=Amem",
            "-c",
            "user.email=amem@localhost",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=.git/amem-disabled-hooks",
        ]);
        git
    }
}
