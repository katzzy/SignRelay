//! Append one managed include, leaving all previous values and includes intact.
use crate::{Error, Result, Store, atomic, command, digest, process::run, read, save};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
fn git(args: &[&str]) -> Result<String> {
    let o = run(
        command("git").args(args),
        Default::default(),
        Duration::from_secs(5),
    )?;
    if !o.ok {
        return Err(Error::Git);
    }
    Ok(std::str::from_utf8(&o.out)
        .map_err(|_| Error::Git)?
        .trim_end_matches(['\n', '\r'])
        .to_string())
}
pub fn config(name: &str, global: bool) -> Option<String> {
    let args = if global {
        vec!["config", "--global", "--includes", "--get", name]
    } else {
        vec!["config", "--get", name]
    };
    git(&args).ok()
}
pub fn target(global: bool) -> Result<PathBuf> {
    let path = if global {
        if let Some(f) = env::var_os("GIT_CONFIG_GLOBAL") {
            PathBuf::from(f)
        } else {
            let home = env::var_os("HOME")
                .map(PathBuf::from)
                .or_else(dirs::home_dir)
                .ok_or(Error::Git)?;
            let main = home.join(".gitconfig");
            let alt = env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".config"))
                .join("git/config");
            if !main.exists() && alt.exists() {
                alt
            } else {
                main
            }
        }
    } else {
        PathBuf::from(git(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "config",
        ])?)
    };
    if !path.is_absolute() || path.is_symlink() || path.exists() && !path.is_file() {
        return Err(Error::Conflict);
    }
    Ok(path)
}
fn slash(p: &Path) -> Result<String> {
    let s = p.to_str().ok_or(Error::Invalid)?;
    if s.contains(['\n', '\r']) {
        return Err(Error::Invalid);
    }
    Ok(if cfg!(windows) {
        s.trim_start_matches(r"\\?\").replace('\\', "/")
    } else {
        s.to_owned()
    })
}
fn quote(p: &Path) -> Result<String> {
    Ok(slash(p)?.replace('\\', "\\\\").replace('"', "\\\""))
}
pub fn active(s: &Store, global: bool) -> bool {
    let Ok(exe) = crate::install::program(&s.root).and_then(|p| Ok(p.canonicalize()?)) else {
        return false;
    };
    config("gpg.openpgp.program", global)
        .and_then(|s| PathBuf::from(s).canonicalize().ok())
        .as_ref()
        == Some(&exe)
        && config("commit.gpgsign", global).as_deref() == Some("true")
        && config("gpg.format", global).as_deref() == Some("openpgp")
}
#[derive(Clone, Serialize, Deserialize)]
struct Record {
    file: PathBuf,
    include: PathBuf,
    block: String,
    contents: String,
    created: bool,
}
struct Lock(Option<PathBuf>);
impl Drop for Lock {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}
fn edit(path: &Path, f: impl FnOnce(&mut Vec<u8>) -> Result<bool>) -> Result<()> {
    if path.is_symlink() {
        return Err(Error::Conflict);
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let tmp = PathBuf::from(name);
    let mut file = fs::File::options()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|_| Error::Conflict)?;
    let mut lock = Lock(Some(tmp));
    let mut buf = if path.try_exists()? {
        file.set_permissions(path.metadata()?.permissions())?;
        fs::read(path)?
    } else {
        vec![]
    };
    let delete = f(&mut buf)?;
    if delete && buf.is_empty() {
        if path.try_exists()? {
            fs::remove_file(path)?
        }
    } else {
        file.write_all(&buf)?;
        file.sync_all()?;
        drop(file);
        fs::rename(lock.0.as_ref().unwrap(), path)?;
        lock.0 = None;
    }
    Ok(())
}
fn record(s: &Store, path: &Path) -> Result<PathBuf> {
    Ok(s.root
        .join(format!("{}.scope", digest(slash(path)?.as_bytes()))))
}
fn locate(data: &[u8], block: &str) -> Result<usize> {
    if block.is_empty() {
        return Err(Error::Conflict);
    }
    let mut hits = data
        .windows(block.len())
        .enumerate()
        .filter(|(_, x)| *x == block.as_bytes());
    let offset = hits.next().ok_or(Error::Conflict)?.0;
    if hits.next().is_some() {
        return Err(Error::Conflict);
    }
    Ok(offset)
}
pub fn enable(s: &Store, file: &Path, key: &str) -> Result<()> {
    let key = crate::gpg::fingerprint(key)?;
    let meta = record(s, file)?;
    let include = meta.with_extension("gitconfig");
    let exe = crate::install::program(&s.root)?;
    let contents = format!(
        "[gpg]\n\tformat = openpgp\n[gpg \"openpgp\"]\n\tprogram = \"{}\"\n[commit]\n\tgpgSign = true\n[user]\n\tsigningKey = {key}!\n",
        quote(&exe)?
    );
    if meta.try_exists()? {
        let old: Record = read(&meta)?;
        locate(&fs::read(file)?, &old.block)?;
        if old.include != include || fs::read_to_string(&include)? != old.contents {
            return Err(Error::Conflict);
        }
        if old.contents != contents {
            atomic(&include, contents.as_bytes())?;
            if let Err(e) = save(
                &meta,
                &Record {
                    contents,
                    ..old.clone()
                },
            ) {
                atomic(&include, old.contents.as_bytes())?;
                return Err(e);
            }
        }
        return Ok(());
    }
    if include.try_exists()? {
        return Err(Error::Conflict);
    }
    let block = format!(
        "\n# SignRelay begin\n[include]\n\tpath = \"{}\"\n# SignRelay end\n",
        quote(&include)?
    );
    let r = Record {
        file: file.to_owned(),
        include,
        block,
        contents,
        created: !file.exists(),
    };
    let result = edit(file, |data| {
        if data.windows(17).any(|w| w == b"# SignRelay begin") {
            return Err(Error::Conflict);
        }
        atomic(&r.include, r.contents.as_bytes())?;
        save(&meta, &r)?;
        data.extend_from_slice(r.block.as_bytes());
        Ok(false)
    });
    if result.is_err() {
        let _ = fs::remove_file(&meta);
        let _ = fs::remove_file(&r.include);
    }
    result
}
pub fn disable(s: &Store, path: &Path) -> Result<()> {
    let meta = record(s, path)?;
    if !meta.try_exists()? {
        return Ok(());
    }
    let r: Record = read(&meta)?;
    if r.file != path
        || r.include != meta.with_extension("gitconfig")
        || fs::read_to_string(&r.include)? != r.contents
    {
        return Err(Error::Conflict);
    }
    edit(path, |data| {
        let i = locate(data, &r.block)?;
        data.drain(i..i + r.block.len());
        Ok(r.created)
    })?;
    fs::remove_file(&r.include)?;
    fs::remove_file(meta)?;
    Ok(())
}
pub fn uninstall(s: &Store) -> Result<()> {
    for f in fs::read_dir(&s.root)? {
        let path = f?.path();
        if path.extension().is_some_and(|v| v == "scope") {
            let r: Record = read(&path)?;
            disable(s, &r.file)?
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transaction_does_not_overwrite_user_changes() {
        let d = tempfile::tempdir().unwrap();
        let s = Store {
            root: d.path().to_owned(),
            ns: "test".into(),
        };
        let file = s.root.join("config");
        let original = b"[user]\r\n\tname = original";
        fs::write(&file, original).unwrap();
        let id = "0".repeat(40);
        enable(&s, &file, &id).unwrap();
        enable(&s, &file, &id).unwrap();
        let mut buf = fs::read(&file).unwrap();
        buf.extend_from_slice(b"\n[tag]\n\tgpgSign = true\n");
        fs::write(&file, buf).unwrap();
        disable(&s, &file).unwrap();
        assert_eq!(
            fs::read(&file).unwrap(),
            [original.as_slice(), b"\n[tag]\n\tgpgSign = true\n"].concat()
        );
    }
    #[test]
    fn respects_git_lock_and_rolls_back() {
        let d = tempfile::tempdir().unwrap();
        let s = Store {
            root: d.path().to_owned(),
            ns: "test".into(),
        };
        let file = s.root.join("config");
        fs::write(file.with_extension("lock"), b"busy").unwrap();
        assert!(enable(&s, &file, &"A".repeat(40)).is_err());
        assert!(!file.exists());
        assert_eq!(fs::read(file.with_extension("lock")).unwrap(), b"busy");
    }
}
