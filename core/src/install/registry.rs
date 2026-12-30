use super::*;
use std::io;
use windows_sys::{
    Win32::{System::Environment::ExpandEnvironmentStringsW, UI::WindowsAndMessaging::*},
    core::w,
};
use winreg::{RegKey, RegValue, enums::*, types::ToRegValue};

pub(super) fn directory() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or(Error::Invalid)?
        .join("Programs")
        .join("SignRelay"))
}
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Ownership {
    created: bool,
    trailing_separator: bool,
}
pub(super) struct PathSetup {
    subkey: String,
}
fn read_path(subkey: &str) -> Result<Option<RegValue<'static>>> {
    let result = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(subkey, KEY_QUERY_VALUE)
        .and_then(|key| key.get_raw_value("Path"));
    match result {
        Ok(v) if matches!(v.vtype, REG_SZ | REG_EXPAND_SZ) => Ok(Some(v)),
        Ok(_) => Err(Error::Conflict),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn text(v: &Option<RegValue<'_>>) -> Result<String> {
    let Some(v) = v else { return Ok(String::new()) };
    if v.bytes.len() % 2 != 0 {
        return Err(Error::Conflict);
    }
    let words = v
        .bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect::<Vec<_>>();
    let s = String::from_utf16(words.strip_suffix(&[0]).unwrap_or(&words))
        .map_err(|_| Error::Conflict)?;
    if s.contains('\0') {
        return Err(Error::Conflict);
    }
    Ok(s)
}
fn normalize(raw: &str) -> String {
    let raw = raw.trim().trim_matches('"');
    let wide: Vec<_> = raw.encode_utf16().chain([0]).collect();
    let mut buffer = vec![0; 32768];
    let len = unsafe {
        ExpandEnvironmentStringsW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32)
    } as usize;
    let expanded = if len > 0 && len <= buffer.len() {
        String::from_utf16_lossy(&buffer[..len - 1])
    } else {
        raw.to_owned()
    };
    expanded
        .replace('/', r"\")
        .trim_end_matches('\\')
        .to_lowercase()
}
fn contains(path: &str, dir: &str) -> bool {
    let target = normalize(dir);
    path.split(';').any(|p| normalize(p) == target)
}
pub(super) struct Change<'a> {
    pub owner: Option<Ownership>,
    subkey: &'a str,
    before: Option<RegValue<'static>>,
    after: Option<Option<RegValue<'static>>>,
}
impl Change<'_> {
    pub fn changed(&self) -> bool {
        self.after.is_some()
    }
    pub fn apply(self) -> Result<()> {
        let Some(after) = self.after else {
            return Ok(());
        };
        let key = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey_with_flags(self.subkey, KEY_SET_VALUE)?
            .0;
        if read_path(self.subkey)? != self.before {
            return Err(Error::Conflict);
        }
        if let Some(raw) = after {
            key.set_raw_value("Path", &raw)?
        } else {
            key.delete_value("Path")?
        }
        if self.subkey == "Environment" {
            // Bounded, best-effort notification. Existing shells keep their environment.
            unsafe {
                SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE,
                    0,
                    w!("Environment") as isize,
                    SMTO_ABORTIFHUNG,
                    200,
                    std::ptr::null_mut(),
                );
            }
        }
        Ok(())
    }
}
impl PathSetup {
    pub fn user() -> Result<Self> {
        Ok(Self {
            subkey: "Environment".into(),
        })
    }
    pub fn configured(&self, dir: &Path, _owner: Option<&Ownership>) -> Result<bool> {
        Ok(contains(
            &text(&read_path(&self.subkey)?)?,
            dir.to_str().ok_or(Error::Invalid)?,
        ))
    }
    pub fn plan(
        &self,
        dir: &Path,
        owner: Option<&Ownership>,
        _configure: bool,
        remove: bool,
    ) -> Result<Change<'_>> {
        let dir = dir.to_str().ok_or(Error::Invalid)?.replace('/', r"\");
        if dir.contains([';', '%', '"']) {
            return Err(Error::Invalid);
        }
        let mut edit = Change {
            owner: owner.cloned(),
            subkey: &self.subkey,
            before: read_path(&self.subkey)?,
            after: None,
        };
        let mut path = text(&edit.before)?;
        if remove {
            let Some(owner) = owner else { return Ok(edit) };
            let mut entries = path.split(';').collect::<Vec<_>>();
            let Some(i) = entries.iter().rposition(|x| *x == dir) else {
                return Ok(edit);
            };
            let last = i + 1 == entries.len();
            entries.remove(i);
            path = entries.join(";");
            if last && owner.trailing_separator {
                path.push(';')
            }
            if owner.created && path.is_empty() {
                edit.after = Some(None);
                return Ok(edit);
            }
        } else {
            if contains(&path, &dir) {
                return Ok(edit);
            }
            let trailing_separator = path.ends_with(';');
            edit.owner = Some(Ownership {
                created: edit.before.is_none(),
                trailing_separator,
            });
            if !path.is_empty() && !trailing_separator {
                path.push(';')
            }
            path.push_str(&dir);
        }
        if path.encode_utf16().count() >= 32767 {
            return Err(Error::Conflict);
        }
        let raw = path.to_reg_value();
        let mut value = RegValue {
            bytes: raw.bytes.into_owned().into(),
            vtype: REG_EXPAND_SZ,
        };
        if edit.before.as_ref().is_some_and(|v| v.vtype == REG_SZ) {
            value.vtype = REG_SZ
        }
        edit.after = Some(Some(value));
        Ok(edit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // An isolated, random HKCU subkey, never the real Environment key.
    struct Sandbox(String);
    impl Sandbox {
        fn new() -> Self {
            Self(format!(
                r"Software\SignRelay-test-{}",
                crate::random().unwrap()
            ))
        }
        fn create(&self) -> RegKey {
            RegKey::predef(HKEY_CURRENT_USER)
                .create_subkey(&self.0)
                .unwrap()
                .0
        }
        fn setup(&self) -> PathSetup {
            PathSetup {
                subkey: self.0.clone(),
            }
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey(&self.0);
        }
    }
    #[test]
    fn install_upgrade_and_preserve_user_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let reg = Sandbox::new();
        let key = reg.create();
        let initial = r"%USERPROFILE%\bin;C:\Example 目录;";
        let mut raw = initial.to_reg_value();
        raw.vtype = REG_EXPAND_SZ;
        key.set_raw_value("Path", &raw).unwrap();
        let i = Installation {
            bin: tmp.path().join("test bin/signrelay.exe"),
            receipt: tmp.path().join("receipt"),
            path: reg.setup(),
        };
        let src = tmp.path().join("download");
        fs::write(&src, b"first").unwrap();
        assert_eq!(i.install(&src, false).unwrap()["path_changed"], true);
        assert_eq!(i.install(&src, false).unwrap()["path_changed"], false);
        assert_eq!(i.install(&src, false).unwrap()["binary_changed"], false);
        let current = key.get_raw_value("Path").unwrap();
        assert_eq!(current.vtype, REG_EXPAND_SZ);
        assert_eq!(
            text(&Some(current)).unwrap(),
            format!("{}{}", initial, i.bin.parent().unwrap().display())
        );
        fs::write(&src, b"second").unwrap();
        assert_eq!(i.install(&src, false).unwrap()["binary_changed"], true);
        assert_eq!(fs::read(&i.bin).unwrap(), b"second");
        fs::write(&i.bin, b"manual").unwrap();
        assert!(matches!(
            i.remove(|| panic!("unexpected cleanup")),
            Err(Error::Conflict)
        ));
        assert!(i.install(&src, false).is_err());
        fs::write(&i.bin, b"second").unwrap();
        assert!(i.remove(|| Ok(())).unwrap());
        assert_eq!(key.get_raw_value("Path").unwrap(), raw);
        assert!(!i.bin.exists());
        assert!(!i.receipt.exists());
        i.install(&src, false).unwrap();
        let path = key.get_value::<String, _>("Path").unwrap();
        key.set_value("Path", &format!(r"{path};C:\New")).unwrap();
        i.remove(|| Ok(())).unwrap();
        assert_eq!(
            key.get_value::<String, _>("Path").unwrap(),
            format!(r"{initial}C:\New")
        );
    }
    #[test]
    fn existing_entries_are_not_claimed() {
        let reg = Sandbox::new();
        let key = reg.create();
        let dir = Path::new(r"C:\Apps\SignRelay");
        key.set_value("Path", &r#"C:\foo;"c:/APPS/signrelay/""#)
            .unwrap();
        let setup = reg.setup();
        let edit = setup.plan(dir, None, false, false).unwrap();
        assert!(!edit.changed() && edit.owner.is_none());
        assert!(!setup.plan(dir, None, false, true).unwrap().changed());
        key.delete_value("Path").unwrap();
        let add = setup.plan(dir, None, false, false).unwrap();
        let owner = add.owner.clone();
        add.apply().unwrap();
        setup
            .plan(dir, owner.as_ref(), false, true)
            .unwrap()
            .apply()
            .unwrap();
        assert!(read_path(&reg.0).unwrap().is_none());
    }
    #[test]
    fn concurrent_path_edits_fail_closed() {
        let reg = Sandbox::new();
        let key = reg.create();
        let setup = reg.setup();
        let edit = setup
            .plan(Path::new(r"C:\Apps\SignRelay"), None, false, false)
            .unwrap();
        key.set_value("Path", &"other").unwrap();
        assert!(matches!(edit.apply(), Err(Error::Conflict)));
        assert_eq!(key.get_value::<String, _>("Path").unwrap(), "other");
    }
    #[test]
    fn running_binary_can_uninstall_itself() {
        // Launch a copy of this test harness in its own directory.
        let exe = env::current_exe().unwrap();
        if exe.file_name().unwrap() == "signrelay-install-test.exe" {
            let root = exe.parent().unwrap();
            let reg = Sandbox::new();
            let i = Installation {
                bin: exe.clone(),
                receipt: root.join("receipt"),
                path: reg.setup(),
            };
            save(
                &i.receipt,
                &Receipt {
                    executable: exe.clone(),
                    sha256: digest(&fs::read(exe).unwrap()),
                    version: "test".into(),
                    path: None,
                },
            )
            .unwrap();
            i.remove(|| Ok(())).unwrap();
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let child = tmp.path().join("signrelay-install-test.exe");
        fs::copy(exe, &child).unwrap();
        let status = std::process::Command::new(&child)
            .arg("running_binary_can_uninstall_itself")
            .current_dir(tmp.path())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(!child.exists());
    }
}
