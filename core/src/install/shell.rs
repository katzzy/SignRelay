use super::*;
use std::os::unix::fs::MetadataExt;
pub(super) fn directory() -> Result<PathBuf> {
    Ok(dirs::home_dir().ok_or(Error::Invalid)?.join(".local/bin"))
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Ownership {
    shell: Shell,
    created: bool,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
enum Shell {
    Bash,
    Zsh,
    Fish,
    Sh,
}
impl Shell {
    fn detect() -> Result<Self> {
        match env::var_os("SHELL")
            .as_deref()
            .and_then(|p| Path::new(p).file_name())
            .and_then(|s| s.to_str())
        {
            Some("bash") => Ok(Self::Bash),
            Some("zsh") => Ok(Self::Zsh),
            Some("fish") => Ok(Self::Fish),
            Some("sh" | "dash" | "ksh") => Ok(Self::Sh),
            _ => Err(Error::Invalid),
        }
    }
    fn file(self) -> &'static str {
        match self {
            Self::Bash => ".bashrc",
            Self::Zsh => ".zshrc",
            Self::Fish => ".config/fish/conf.d/signrelay.fish",
            Self::Sh => ".profile",
        }
    }
    fn block(self) -> String {
        let line = match self {
            Self::Fish => {
                r#"contains -- "$HOME/.local/bin" $PATH; or set -gx PATH $PATH "$HOME/.local/bin""#
            }
            _ => {
                r#"case ":$PATH:" in
    *:"$HOME/.local/bin":*) ;;
    *) export PATH="${PATH:+$PATH:}$HOME/.local/bin" ;;
esac"#
            }
        };
        format!("\n# SignRelay PATH begin\n{line}\n# SignRelay PATH end\n")
    }
}
pub(super) struct PathSetup {
    home: PathBuf,
}
pub(super) struct Change {
    pub owner: Option<Ownership>,
    file: PathBuf,
    before: Option<Vec<u8>>,
    after: Option<Option<Vec<u8>>>,
}
fn load(file: &Path) -> Result<Option<Vec<u8>>> {
    if file.is_symlink() {
        return Err(Error::Conflict);
    }
    if !file.try_exists()? {
        return Ok(None);
    }
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
        return Err(Error::Conflict);
    }
    Ok(Some(fs::read(file)?))
}
impl Change {
    pub fn changed(&self) -> bool {
        self.after.is_some()
    }
    pub fn apply(self) -> Result<()> {
        let Some(after) = self.after else {
            return Ok(());
        };
        if load(&self.file)? != self.before {
            return Err(Error::Conflict);
        }
        if let Some(bytes) = after {
            let parent = self.file.parent().ok_or(Error::Invalid)?;
            fs::create_dir_all(parent)?;
            let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
            if self.before.is_some() {
                tmp.as_file()
                    .set_permissions(self.file.metadata()?.permissions())?
            }
            tmp.write_all(&bytes)?;
            tmp.as_file().sync_all()?;
            tmp.persist(self.file).map_err(|e| e.error)?;
        } else {
            fs::remove_file(self.file)?
        }
        Ok(())
    }
}
impl PathSetup {
    pub fn user() -> Result<Self> {
        Ok(Self {
            home: dirs::home_dir().ok_or(Error::Invalid)?,
        })
    }
    pub fn configured(&self, dir: &Path, owner: Option<&Ownership>) -> Result<bool> {
        if let Some(o) = owner {
            let buf = load(&self.home.join(o.shell.file()))?.unwrap_or_default();
            let block = o.shell.block();
            return Ok(buf.windows(block.len()).any(|w| w == block.as_bytes()));
        }
        Ok(env::split_paths(&env::var_os("PATH").unwrap_or_default()).any(|p| same(dir, &p)))
    }
    pub fn plan(
        &self,
        dir: &Path,
        owner: Option<&Ownership>,
        configure: bool,
        remove: bool,
    ) -> Result<Change> {
        let mut edit = Change {
            owner: owner.cloned(),
            file: PathBuf::new(),
            before: None,
            after: None,
        };
        if owner.is_none() && (remove || !configure || self.configured(dir, None)?) {
            return Ok(edit);
        }
        let shell = match owner {
            Some(o) => o.shell,
            None => Shell::detect()?,
        };
        edit.file = self.home.join(shell.file());
        edit.before = load(&edit.file)?;
        let mut buf = edit.before.clone().unwrap_or_default();
        let block = shell.block();
        let mut positions = buf
            .windows(block.len())
            .enumerate()
            .filter_map(|(i, b)| (b == block.as_bytes()).then_some(i));
        let pos = positions.next();
        if positions.next().is_some() {
            return Err(Error::Conflict);
        }
        if let Some(i) = pos {
            if remove {
                buf.drain(i..i + block.len());
                edit.after = Some(if buf.is_empty() && owner.is_some_and(|o| o.created) {
                    None
                } else {
                    Some(buf)
                });
            }
        } else if buf
            .windows(b"# SignRelay PATH".len())
            .any(|v| v == b"# SignRelay PATH")
        {
            return Err(Error::Conflict);
        } else if !remove && configure {
            edit.owner = Some(Ownership {
                shell,
                created: edit.before.is_none(),
            });
            buf.extend_from_slice(block.as_bytes());
            edit.after = Some(Some(buf));
        } else {
            edit.owner = None;
        }
        Ok(edit)
    }
}
