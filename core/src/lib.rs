//! Shared signing, storage and Git configuration services.
pub mod agent;
pub mod git;
pub mod gpg;
pub mod install;
mod process;
mod vault;

pub use process::command;
use secrecy::{ExposeSecret, SecretBox};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use thiserror::Error;
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, Error>;
pub type Password = SecretBox<[u8]>;
pub const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid arguments, fingerprint or input")]
    Invalid,
    #[error("select a password-protected local signing key with --key FULL_FINGERPRINT")]
    Key,
    #[error("GnuPG failed; check the key, passphrase, loopback support and gpg-connect-agent")]
    Gpg,
    #[error("credential unavailable; run signrelay unlock or enable with a passphrase")]
    Locked,
    #[error("credential backend unavailable or locked")]
    Backend,
    #[error("operation timed out")]
    Timeout,
    #[error("configuration conflict or another operation in progress")]
    Conflict,
    #[error("Git configuration failed; check scope and repository")]
    Git,
    #[error("file, pipe or executable unavailable")]
    Io(#[from] std::io::Error),
    #[error("invalid state or protocol data")]
    State(#[from] serde_json::Error),
}
impl Error {
    pub fn info(&self) -> (i32, &'static str) {
        match self {
            Self::Invalid => (2, "INVALID_INPUT"),
            Self::Key => (3, "KEY"),
            Self::Gpg => (4, "GPG"),
            Self::Locked => (5, "LOCKED"),
            Self::Backend => (6, "BACKEND"),
            Self::Timeout => (7, "TIMEOUT"),
            Self::Conflict => (8, "CONFLICT"),
            Self::Git => (9, "GIT"),
            Self::Io(_) => (10, "IO"),
            Self::State(_) => (11, "STATE"),
        }
    }
}
pub fn password(mut b: Zeroizing<Vec<u8>>) -> Result<Password> {
    if b.last() == Some(&b'\n') {
        b.pop();
        if b.last() == Some(&b'\r') {
            b.pop();
        }
    }
    if b.is_empty() || b.len() > 4096 || b.iter().any(|v| matches!(v, 0 | 10 | 13)) {
        return Err(Error::Invalid);
    }
    Ok(SecretBox::new(b.to_vec().into_boxed_slice()))
}
pub fn digest(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
pub fn random() -> Result<String> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(|_| Error::Backend)?;
    Ok(digest(&b))
}
pub fn atomic(path: &Path, b: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::Invalid)?)?;
    tmp.write_all(b)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|x| x.error)?;
    Ok(())
}
pub fn save(path: &Path, x: &impl Serialize) -> Result<()> {
    atomic(path, &serde_json::to_vec_pretty(x)?)
}
pub fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub fn lock_file(path: &Path) -> Result<File> {
    let f = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    fs2::FileExt::try_lock_exclusive(&f).map_err(|_| Error::Conflict)?;
    Ok(f)
}
#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
    pub ns: String,
}
impl Store {
    pub fn directory() -> Result<PathBuf> {
        let root = env::var_os("SIGNRELAY_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::data_local_dir().map(|p| p.join("SignRelay")))
            .ok_or(Error::Invalid)?;
        if !root.is_absolute() || root.is_symlink() {
            return Err(Error::Invalid);
        }
        Ok(root)
    }
    pub fn open() -> Result<Self> {
        let root = Self::directory()?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, MetadataExt};
            builder.mode(0o700).create(&root)?;
            let m = root.symlink_metadata()?;
            if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
                return Err(Error::Conflict);
            }
        }
        #[cfg(windows)]
        builder.create(&root)?;
        let home = env::var("GNUPGHOME").unwrap_or_default();
        if !home.is_empty() && !Path::new(&home).is_absolute() && !home.starts_with('/') {
            return Err(Error::Invalid);
        }
        #[cfg(windows)]
        let home = home.replace('\\', "/");
        let ns = digest(home.as_bytes());
        Ok(Self { root, ns })
    }
    pub fn path(&self, key: &str) -> Result<PathBuf> {
        let key = gpg::fingerprint(key)?;
        Ok(self.root.join(format!("{}-{key}.json", self.ns)))
    }
    pub fn get(&self, key: &str) -> Result<Profile> {
        let path = self.path(key)?;
        if !path.try_exists()? {
            return Err(Error::Locked);
        }
        let p: Profile = read(&path)?;
        if self.path(&p.key.fingerprint)? != path
            || !p.tool.exe.is_absolute()
            || p.id.len() != 64
            || !p.id.bytes().all(|c| c.is_ascii_hexdigit())
            || !(1..=300).contains(&p.seconds)
        {
            return Err(Error::Invalid);
        }
        Ok(p)
    }
    pub fn put(&self, p: &Profile) -> Result<()> {
        save(&self.path(&p.key.fingerprint)?, p)
    }
    pub fn tool(&self, path: Option<&Path>) -> Result<gpg::Tool> {
        let file = self.root.join(format!("{}.tool", self.ns));
        if path.is_none() && file.try_exists()? {
            return read(&file);
        }
        gpg::Tool::discover(path)
    }
    pub fn register(&self, p: &Profile) -> Result<()> {
        save(&self.root.join(format!("{}.tool", self.ns)), &p.tool)?;
        self.put(p)
    }
    pub fn guard(&self) -> Result<File> {
        lock_file(&self.root.join("manage.lock"))
    }
    /// Keep enrollment probes and cache clearing separate from active signing.
    pub fn signing_guard(&self) -> Result<File> {
        let f = File::open(self.root.join("manage.lock"))?;
        fs2::FileExt::try_lock_shared(&f).map_err(|_| Error::Conflict)?;
        Ok(f)
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub key: gpg::Key,
    pub tool: gpg::Tool,
    pub backend: String,
    pub id: String,
    pub seconds: u64,
    pub locked: bool,
}
impl Profile {
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.seconds)
    }
    pub fn enroll(&mut self, s: &Store, pw: &Password) -> Result<()> {
        self.tool.check(&self.key, pw, self.timeout())?;
        let auto = self.backend == "auto";
        for name in vault::choices() {
            if !auto && self.backend != *name {
                continue;
            }
            if *name == "memory" {
                self.backend = name.to_string();
                agent::start(s, self, pw)?;
                return Ok(());
            }
            if vault::write(s, name, &self.id, pw).is_ok() {
                if let Ok(back) = vault::load(s, name, &self.id)
                    && back.expose_secret() == pw.expose_secret()
                {
                    self.backend = name.to_string();
                    return Ok(());
                }
                vault::remove(s, name, &self.id)?;
            }
        }
        Err(Error::Backend)
    }
    pub fn available(&self, s: &Store) -> bool {
        !self.locked
            && if self.backend == "memory" {
                agent::running(s, self)
            } else {
                vault::load(s, &self.backend, &self.id).is_ok()
            }
    }
    pub fn sign(&self, s: &Store, data: &[u8]) -> Result<gpg::Signature> {
        if self.locked {
            return Err(Error::Locked);
        }
        if self.backend == "memory" {
            return agent::sign(s, self, data);
        }
        let pw = vault::load(s, &self.backend, &self.id)?;
        self.tool.sign(&self.key, &pw, data, self.timeout())
    }
    pub fn stop(&self, s: &Store) -> Result<()> {
        if self.backend == "memory" {
            agent::stop(s, self)?
        }
        self.tool.clear(&self.key, self.timeout())
    }
    pub fn remove(&self, s: &Store) -> Result<()> {
        self.stop(s)?;
        if self.backend != "memory" {
            vault::remove(s, &self.backend, &self.id)?
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_lines() {
        for b in ["", "x\nx", "x\0", "x\rx"] {
            assert!(password(Zeroizing::new(b.as_bytes().to_vec())).is_err())
        }
    }
    #[test]
    fn preserve_spaces() {
        assert_eq!(
            password(Zeroizing::new(b" a \r\n".to_vec()))
                .unwrap()
                .expose_secret(),
            b" a "
        )
    }
}
