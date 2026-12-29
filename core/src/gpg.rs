use crate::{
    Error, Password, Result, command,
    process::{Output, run},
    random,
};
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use std::{
    env,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use zeroize::Zeroizing;
const SHORT: Duration = Duration::from_secs(8);
#[derive(Clone, Serialize, Deserialize)]
pub struct Tool {
    pub exe: PathBuf,
    pub home: String,
    pub msys: bool,
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Key {
    pub fingerprint: String,
    pub primary: String,
    pub grip: String,
    pub uid: String,
}
#[derive(Serialize, Deserialize)]
pub struct Signature {
    pub armor: String,
    pub status: String,
}
pub fn fingerprint(s: &str) -> Result<String> {
    let s = s.strip_suffix('!').unwrap_or(s);
    if !matches!(s.len(), 40 | 64) || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Key);
    }
    Ok(s.to_ascii_uppercase())
}
fn path_str(p: &Path, msys: bool) -> Result<String> {
    let raw = p.to_str().ok_or(Error::Invalid)?;
    if msys {
        let s = raw.trim_start_matches(r"\\?\").replace('\\', "/");
        if s.as_bytes().get(1) == Some(&b':') {
            return Ok(format!("/{}{}", s[..1].to_ascii_lowercase(), &s[2..]));
        }
        return Ok(s);
    }
    Ok(raw.to_owned())
}
fn sibling(exe: &Path, name: &str) -> PathBuf {
    exe.with_file_name(format!("{}{}", name, env::consts::EXE_SUFFIX))
}
impl Tool {
    pub fn discover(path: Option<&Path>) -> Result<Self> {
        let mut paths = vec![];
        if let Some(p) = path {
            paths.push(p.to_path_buf())
        } else {
            for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default())
                .filter(|p| p.is_absolute())
            {
                for n in ["gpg", "gpg2"] {
                    paths.push(dir.join(format!("{}{}", n, env::consts::EXE_SUFFIX)))
                }
            }
            #[cfg(windows)]
            for root in ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(env::var_os)
            {
                for sub in ["GnuPG/bin/gpg.exe", "Git/usr/bin/gpg.exe"] {
                    paths.push(PathBuf::from(&root).join(sub))
                }
            }
        }
        let exe = paths
            .into_iter()
            .find(|p| p.is_absolute() && p.is_file() && sibling(p, "gpgconf").is_file())
            .ok_or(Error::Gpg)?;
        if exe.canonicalize()? == env::current_exe()?.canonicalize()? {
            return Err(Error::Invalid);
        }
        let msys = cfg!(windows) && exe.with_file_name("msys-2.0.dll").is_file();
        let mut c = command(sibling(&exe, "gpgconf"));
        if let Some(h) = env::var_os("GNUPGHOME") {
            c.env("GNUPGHOME", path_str(Path::new(&h), msys)?);
        }
        let o = run(
            c.args(["--list-dirs", "homedir"]),
            Default::default(),
            SHORT,
        )?;
        let home = String::from_utf8_lossy(&o.out)
            .trim()
            .replace("%3a", ":")
            .replace("%3A", ":")
            .replace("%25", "%");
        if !o.ok || home.is_empty() {
            return Err(Error::Gpg);
        }
        Ok(Self { exe, home, msys })
    }
    fn cmd(&self) -> Command {
        let mut c = command(&self.exe);
        c.env("GNUPGHOME", &self.home).args([
            "--no-options",
            "--batch",
            "--no-tty",
            "--no-auto-key-retrieve",
        ]);
        c
    }
    pub fn version(&self) -> Result<String> {
        let o = run(self.cmd().arg("--version"), Default::default(), SHORT)?;
        let line = String::from_utf8_lossy(&o.out)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        if !o.ok || !line.contains("GnuPG") {
            return Err(Error::Gpg);
        }
        Ok(line)
    }
    pub fn keys(&self) -> Result<Vec<Key>> {
        let o = run(
            self.cmd().args([
                "--with-colons",
                "--with-keygrip",
                "--with-subkey-fingerprint",
                "--list-secret-keys",
            ]),
            Default::default(),
            SHORT,
        )?;
        if !o.ok {
            return Err(Error::Gpg);
        }
        Ok(parse(&String::from_utf8_lossy(&o.out)))
    }
    pub fn clear(&self, k: &Key, t: Duration) -> Result<()> {
        let grip = fingerprint(&k.grip)?;
        let o = run(
            command(sibling(&self.exe, "gpg-connect-agent"))
                .env("GNUPGHOME", &self.home)
                .args([&format!("CLEAR_PASSPHRASE --mode=normal {grip}"), "/bye"]),
            Default::default(),
            t,
        )?;
        if !o.ok || !o.out.starts_with(b"OK") {
            return Err(Error::Gpg);
        }
        Ok(())
    }
    pub fn sign(&self, k: &Key, pw: &Password, data: &[u8], t: Duration) -> Result<Signature> {
        // GnuPG consumes exactly one LF-terminated line from fd 0 before reading
        // the detached message. Keep the stream binary, including leading newlines.
        let mut input = Zeroizing::new(Vec::with_capacity(
            pw.expose_secret().len() + 1 + data.len(),
        ));
        input.extend_from_slice(pw.expose_secret());
        input.push(b'\n');
        input.extend_from_slice(data);
        let o = run(
            self.cmd().args([
                "--pinentry-mode",
                "loopback",
                "--passphrase-fd",
                "0",
                "--status-fd=2",
                "-bsau",
                &format!("{}!", fingerprint(&k.fingerprint)?),
            ]),
            input,
            t,
        )?;
        let status = String::from_utf8_lossy(&o.err)
            .lines()
            .find(|l| l.starts_with("[GNUPG:] SIG_CREATED ") && l.ends_with(&k.fingerprint))
            .ok_or(Error::Gpg)?
            .to_string();
        if !o.ok || !o.out.starts_with(b"-----BEGIN PGP SIGNATURE-----") {
            return Err(Error::Gpg);
        }
        Ok(Signature {
            armor: String::from_utf8_lossy(&o.out).into_owned(),
            status: status + "\n",
        })
    }
    pub fn check(&self, k: &Key, pw: &Password, t: Duration) -> Result<()> {
        self.clear(k, t)?;
        let nonce = random()?;
        // Never register an arbitrary string for an unprotected key, or
        // mistake a successful signature from an external cache for validation.
        let probe = run(
            self.cmd().args([
                "--pinentry-mode",
                "error",
                "-bsau",
                &format!("{}!", fingerprint(&k.fingerprint)?),
            ]),
            Zeroizing::new(nonce.as_bytes().to_vec()),
            t,
        )?;
        if probe.ok {
            return Err(Error::Key);
        }
        let sig = self.sign(k, pw, nonce.as_bytes(), t)?;
        self.validate(k, &sig, nonce.as_bytes(), t)
    }
    pub fn validate(&self, k: &Key, sig: &Signature, data: &[u8], t: Duration) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new()?;
        tmp.write_all(sig.armor.as_bytes())?;
        let o = self.verify_file(tmp.path(), data, t)?;
        if !o.ok
            || !String::from_utf8_lossy(&o.out)
                .lines()
                .any(|l| l.starts_with(&format!("[GNUPG:] VALIDSIG {} ", k.fingerprint)))
        {
            return Err(Error::Gpg);
        }
        Ok(())
    }
    fn verify_file(&self, path: &Path, data: &[u8], t: Duration) -> Result<Output> {
        run(
            self.cmd().args([
                "--pinentry-mode",
                "error",
                "--keyid-format=long",
                "--status-fd=1",
                "--verify",
                "--",
                &path_str(path, self.msys)?,
                "-",
            ]),
            Zeroizing::new(data.to_vec()),
            t,
        )
    }
    pub fn verify(&self, path: &Path, data: &[u8], t: Duration) -> Result<bool> {
        if !path.is_file() {
            return Err(Error::Invalid);
        }
        let o = self.verify_file(path, data, t)?;
        std::io::stdout().write_all(&o.out)?;
        std::io::stderr().write_all(&o.err)?;
        Ok(o.ok)
    }
}
fn parse(s: &str) -> Vec<Key> {
    let mut keys: Vec<Key> = vec![];
    let mut primary = String::new();
    let mut uid = String::new();
    let mut fpr = String::new();
    let mut valid = false;
    let mut master = false;
    let mut usable = false;
    for line in s.lines() {
        let v: Vec<_> = line.split(':').collect();
        let field = |n: usize| v.get(n).copied().unwrap_or("");
        match field(0) {
            "sec" | "ssb" => {
                master = field(0) == "sec";
                fpr.clear();
                let alive = !matches!(field(1), "r" | "e" | "d" | "i") && !field(11).contains('D');
                if master {
                    primary.clear();
                    uid.clear();
                    usable = alive
                }
                valid = usable && alive && field(11).contains('s') && field(14) == "+";
            }
            "fpr" => {
                fpr = field(9).to_owned();
                if master {
                    primary.clone_from(&fpr)
                }
            }
            "uid" if uid.is_empty() => {
                uid = field(9).to_string();
                for k in keys.iter_mut().filter(|k| k.primary == primary) {
                    k.uid.clone_from(&uid)
                }
            }
            "grp" if valid && fingerprint(&fpr).is_ok() && fingerprint(field(9)).is_ok() => {
                keys.push(Key {
                    fingerprint: fpr.clone(),
                    primary: primary.clone(),
                    grip: field(9).to_owned(),
                    uid: uid.clone(),
                });
                valid = false;
            }
            _ => {}
        }
    }
    keys
}
pub fn select(keys: &[Key], name: Option<&str>) -> Result<Key> {
    let name = name.map(fingerprint).transpose()?;
    let mut options = keys.iter().filter(|k| {
        name.as_ref()
            .is_none_or(|n| *n == k.fingerprint || *n == k.primary)
    });
    let first = options.next().ok_or(Error::Key)?;
    if options.next().is_some() && name.as_ref() != Some(&first.fingerprint) {
        return Err(Error::Key);
    }
    Ok(first.clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn msys_paths() {
        assert_eq!(path_str(Path::new(r"C:\a b\c"), true).unwrap(), "/c/a b/c")
    }
    #[test]
    fn full_only() {
        assert!(fingerprint("DEADBEEF").is_err());
        assert!(fingerprint(&"A".repeat(40)).is_ok());
        assert!(fingerprint(&".".repeat(40)).is_err())
    }
}
#[cfg(test)]
mod key_tests {
    use super::*;
    #[test]
    fn subkey_selection_skips_cards_and_expired_keys() {
        let primary = "1".repeat(40);
        let sub = "2".repeat(40);
        let rows = format!(
            "sec:u:255:22:id:0::::::cSC:::+:\nfpr:::::::::{primary}:\nuid:u::::::::Local:\nssb:u:255:22:id:0::::::s:::+:\nfpr:::::::::{sub}:\ngrp:::::::::{sub}:\nssb:e:255:22:id:0::::::s:::+:\nfpr:::::::::{primary}:\ngrp:::::::::{primary}:\nssb:u:255:22:id:0::::::s:::D2760001:\nfpr:::::::::{primary}:\ngrp:::::::::{primary}:"
        );
        let keys = parse(&rows);
        assert_eq!(keys.len(), 1);
        assert_eq!(select(&keys, Some(&primary)).unwrap().fingerprint, sub);
        assert_eq!(keys[0].uid, "Local");
    }
}
