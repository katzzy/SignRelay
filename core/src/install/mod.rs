//! User-scoped binary and PATH ownership. Git activation stays explicit.
use crate::{Error, Result, Store, digest, read, save};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};
#[cfg(unix)]
#[path = "shell.rs"]
mod platform;
#[cfg(windows)]
#[path = "registry.rs"]
mod platform;
use platform::{Ownership, PathSetup};

#[derive(Serialize, Deserialize)]
struct Receipt {
    executable: PathBuf,
    version: String,
    sha256: String,
    path: Option<Ownership>,
}

struct Installation {
    bin: PathBuf,
    receipt: PathBuf,
    path: PathSetup,
}
fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(),b.canonicalize()),(Ok(x),Ok(y)) if x==y)
}
fn lookup(bin: &Path) -> (bool, bool) {
    let path = env::var_os("PATH").unwrap_or_default();
    let dirs = env::split_paths(&path).collect::<Vec<_>>();
    let first = dirs
        .iter()
        .map(|dir| dir.join(bin.file_name().unwrap()))
        .find(|p| p.is_file());
    (
        dirs.iter().any(|dir| same(dir, bin.parent().unwrap())),
        first.is_some_and(|p| same(&p, bin)),
    )
}
fn put(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    let parent = path.parent().ok_or(Error::Invalid)?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    Ok(())
}
impl Installation {
    fn user(root: &Path) -> Result<Self> {
        let dir = platform::directory()?;
        if !dir.is_absolute() || dir.is_symlink() {
            return Err(Error::Conflict);
        }
        Ok(Self {
            bin: dir.join(format!("signrelay{}", env::consts::EXE_SUFFIX)),
            receipt: root.join("installation.json"),
            path: PathSetup::user()?,
        })
    }
    fn previous(&self) -> Result<Option<Receipt>> {
        if !self.receipt.try_exists()? {
            return Ok(None);
        }
        let r: Receipt = read(&self.receipt)?;
        if r.executable != self.bin || self.bin.is_symlink() {
            return Err(Error::Conflict);
        }
        Ok(Some(r))
    }
    fn checked_bytes(&self, r: Option<&Receipt>) -> Result<Option<Vec<u8>>> {
        if self.bin.is_symlink() {
            return Err(Error::Conflict);
        }
        if !self.bin.try_exists()? {
            return Ok(None);
        }
        let record = r.ok_or(Error::Conflict)?;
        let data = fs::read(&self.bin)?;
        if digest(&data) != record.sha256 {
            return Err(Error::Conflict);
        }
        Ok(Some(data))
    }
    fn status(&self) -> Result<Value> {
        let r = self.previous()?;
        let (on_path, active) = lookup(&self.bin);
        let managed = r.is_some();
        let installed = managed && self.checked_bytes(r.as_ref()).is_ok_and(|v| v.is_some());
        let configured = self.path.configured(
            self.bin.parent().unwrap(),
            r.as_ref().and_then(|r| r.path.as_ref()),
        )?;
        let hint = if !installed {
            if self.bin.exists() {
                "Existing binary is unmanaged or changed. Inspect it before installing."
            } else {
                "Run signrelay install."
            }
        } else if !configured && !cfg!(windows) && !on_path {
            "Run install --configure-shell or add ~/.local/bin to PATH."
        } else if !on_path {
            "Open a new terminal or restart the calling application."
        } else if !active {
            "Another signrelay appears earlier in PATH. Check command resolution."
        } else {
            ""
        };
        Ok(
            json!({"installed":installed,"managed":managed,"executable":self.bin,
            "version":r.as_ref().map(|r|&r.version),"on_path":on_path,"active":active,
            "path_configured":configured,"path_managed":r.is_some_and(|v|v.path.is_some()),"hint":hint}),
        )
    }
    fn install(&self, source: &Path, configure_shell: bool) -> Result<Value> {
        let prev = self.previous()?;
        let old = self.checked_bytes(prev.as_ref())?;
        let bytes = fs::read(source)?;
        let changed = old.as_ref() != Some(&bytes);
        let dir = self.bin.parent().unwrap();
        let edit = self.path.plan(
            dir,
            prev.as_ref().and_then(|r| r.path.as_ref()),
            configure_shell,
            false,
        )?;
        let next = Receipt {
            executable: self.bin.clone(),
            version: env!("CARGO_PKG_VERSION").into(),
            sha256: digest(&bytes),
            path: edit.owner.clone(),
        };
        let path_changed = edit.changed();
        if changed {
            put(&self.bin, &bytes, old.is_some())?
        }
        if let Err(e) = save(&self.receipt, &next).and_then(|_| edit.apply()) {
            if changed {
                match old {
                    Some(data) => put(&self.bin, &data, true)?,
                    None => fs::remove_file(&self.bin)?,
                }
            }
            if let Some(r) = prev {
                save(&self.receipt, &r)?
            } else if self.receipt.try_exists()? {
                fs::remove_file(&self.receipt)?
            }
            return Err(e);
        }
        let mut status = self.status()?;
        status["binary_changed"] = json!(changed);
        status["path_changed"] = json!(path_changed);
        Ok(status)
    }
    fn remove(&self, cleanup: impl FnOnce() -> Result<()>) -> Result<bool> {
        let Some(r) = self.previous()? else {
            cleanup()?;
            return Ok(false);
        };
        let present = self.checked_bytes(Some(&r))?.is_some();
        let edit = self
            .path
            .plan(self.bin.parent().unwrap(), r.path.as_ref(), false, true)?;
        cleanup()?;
        edit.apply()?;
        if present {
            #[cfg(windows)]
            if same(&self.bin, &env::current_exe()?) {
                self_replace::self_delete()?;
            } else {
                fs::remove_file(&self.bin)?
            }
            #[cfg(unix)]
            fs::remove_file(&self.bin)?;
        }
        fs::remove_file(&self.receipt)?;
        Ok(true)
    }
}
pub fn check() -> Result<Value> {
    Installation::user(&Store::directory()?)?.status()
}
pub fn install(store: &Store, configure_shell: bool) -> Result<Value> {
    Installation::user(&store.root)?.install(&env::current_exe()?, configure_shell)
}
pub fn uninstall(store: &Store, cleanup: impl FnOnce() -> Result<()>) -> Result<bool> {
    if !store.root.join("installation.json").try_exists()? {
        cleanup()?;
        return Ok(false);
    }
    Installation::user(&store.root)?.remove(cleanup)
}
pub fn program(root: &Path) -> Result<PathBuf> {
    if !root.join("installation.json").try_exists()? {
        return Ok(env::current_exe()?);
    }
    let i = Installation::user(root)?;
    i.checked_bytes(i.previous()?.as_ref())?
        .ok_or(Error::Conflict)?;
    Ok(i.bin)
}
