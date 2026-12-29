use crate::{Error, Password, Result, Store};
use secrecy::ExposeSecret;
use std::fs;
use zeroize::Zeroizing;

pub fn choices() -> &'static [&'static str] {
    #[cfg(windows)]
    return &["dpapi", "memory"];
    #[cfg(target_os = "macos")]
    return &["keychain", "memory"];
    #[cfg(target_os = "linux")]
    return &["systemd", "secret-service", "memory"];
}
fn path(s: &Store, id: &str) -> std::path::PathBuf {
    s.root.join(format!("{id}.sealed"))
}

pub fn write(s: &Store, name: &str, id: &str, pw: &Password) -> Result<()> {
    #[cfg(target_os = "macos")]
    let _ = s;
    let b = pw.expose_secret();
    match name {
        #[cfg(windows)]
        "dpapi" => crate::atomic(&path(s, id), &dpapi(b, id, true)?),
        #[cfg(target_os = "linux")]
        "systemd" => crate::atomic(&path(s, id), &systemd(b, id, true)?),
        #[cfg(target_os = "linux")]
        "secret-service" => service(id, Some(b)).map(|_| ()),
        #[cfg(target_os = "macos")]
        "keychain" => keychain(id, Some(b)).map(|_| ()),
        _ => Err(Error::Backend),
    }
}
pub fn load(s: &Store, name: &str, id: &str) -> Result<Password> {
    #[cfg(target_os = "macos")]
    let _ = s;
    let bytes = match name {
        #[cfg(windows)]
        "dpapi" => dpapi(&fs::read(path(s, id))?, id, false)?,
        #[cfg(target_os = "linux")]
        "systemd" => systemd(&fs::read(path(s, id))?, id, false)?,
        #[cfg(target_os = "linux")]
        "secret-service" => service(id, None)?,
        #[cfg(target_os = "macos")]
        "keychain" => keychain(id, None)?,
        _ => return Err(Error::Backend),
    };
    crate::password(bytes)
}
pub fn remove(s: &Store, name: &str, id: &str) -> Result<()> {
    match name {
        "dpapi" | "systemd" => {
            let file = path(s, id);
            if file.try_exists()? {
                fs::remove_file(file)?
            }
            Ok(())
        }
        #[cfg(target_os = "linux")]
        "secret-service" => service(id, Some(&[])).map(|_| ()),
        #[cfg(target_os = "macos")]
        "keychain" => keychain(id, Some(&[])).map(|_| ()),
        _ => Err(Error::Backend),
    }
}
#[cfg(windows)]
fn dpapi(b: &[u8], id: &str, seal: bool) -> Result<Zeroizing<Vec<u8>>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    use zeroize::Zeroize;
    let blob = |v: &[u8]| CRYPT_INTEGER_BLOB {
        cbData: v.len() as u32,
        pbData: v.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the output. Erase it before returning it to the local heap.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &blob(b),
                null(),
                &blob(id.as_bytes()),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &blob(b),
                null_mut(),
                &blob(id.as_bytes()),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(Error::Backend);
        }
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let copy = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(out.pbData.cast());
        Ok(copy)
    }
}
#[cfg(target_os = "macos")]
fn keychain(id: &str, input: Option<&[u8]>) -> Result<Zeroizing<Vec<u8>>> {
    use security_framework::{os::macos::keychain::SecKeychain, passwords::*};
    let _guard = SecKeychain::disable_user_interaction().map_err(|_| Error::Backend)?;
    let name = "SignRelay OpenPGP";
    match input {
        None => get_generic_password(name, id),
        Some([]) => delete_generic_password(name, id).map(|_| vec![]),
        Some(bytes) => set_generic_password(name, id, bytes).map(|_| vec![]),
    }
    .map(Zeroizing::new)
    .map_err(|_| Error::Backend)
}
#[cfg(target_os = "linux")]
fn systemd(b: &[u8], id: &str, seal: bool) -> Result<Zeroizing<Vec<u8>>> {
    let o = crate::process::run(
        crate::command("/usr/bin/systemd-creds").args([
            "--user",
            "--no-ask-password",
            &format!("--name=signrelay-{id}"),
            if seal { "encrypt" } else { "decrypt" },
            "-",
            "-",
        ]),
        Zeroizing::new(b.to_vec()),
        std::time::Duration::from_secs(4),
    )?;
    if !o.ok || o.out.is_empty() {
        return Err(Error::Backend);
    }
    Ok(o.out)
}
#[cfg(target_os = "linux")]
fn service(id: &str, input: Option<&[u8]>) -> Result<Zeroizing<Vec<u8>>> {
    use std::collections::HashMap;
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::{OwnedObjectPath, OwnedValue, Value},
    };
    const DEST: &str = "org.freedesktop.secrets";
    const ROOT: &str = "/org/freedesktop/secrets";
    // Only a local session bus. Never call Unlock or Prompt, even during setup.
    let addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if !addr.starts_with("unix:") || addr.contains(';') {
        return Err(Error::Backend);
    }
    let fail = |_: zbus::Error| Error::Backend;
    let c = Connection::session().map_err(fail)?;
    let svc = Proxy::new(&c, DEST, ROOT, "org.freedesktop.Secret.Service").map_err(fail)?;
    let alias: OwnedObjectPath = svc.call("ReadAlias", &("default",)).map_err(fail)?;
    if alias.as_str() == "/" {
        return Err(Error::Backend);
    }
    let collection =
        Proxy::new(&c, DEST, &alias, "org.freedesktop.Secret.Collection").map_err(fail)?;
    if collection.get_property::<bool>("Locked").map_err(fail)? {
        return Err(Error::Backend);
    }
    let attrs = HashMap::from([("application", "signrelay"), ("id", id)]);
    let (_, session): (OwnedValue, OwnedObjectPath) = svc
        .call("OpenSession", &("plain", Value::from("")))
        .map_err(fail)?;
    if let Some(bytes) = input.filter(|v| !v.is_empty()) {
        let props = HashMap::from([
            (
                "org.freedesktop.Secret.Item.Label",
                Value::from("SignRelay OpenPGP"),
            ),
            ("org.freedesktop.Secret.Item.Attributes", Value::from(attrs)),
        ]);
        let secret = (
            &session,
            Vec::<u8>::new(),
            bytes,
            "application/octet-stream",
        );
        let (item, prompt): (OwnedObjectPath, OwnedObjectPath) = collection
            .call("CreateItem", &(props, secret, true))
            .map_err(fail)?;
        if prompt.as_str() != "/" || item.as_str() == "/" {
            return Err(Error::Backend);
        }
        return Ok(Default::default());
    }
    let items: Vec<OwnedObjectPath> = collection.call("SearchItems", &(attrs,)).map_err(fail)?;
    let [path] = items.as_slice() else {
        return Err(Error::Backend);
    };
    let item = Proxy::new(&c, DEST, path, "org.freedesktop.Secret.Item").map_err(fail)?;
    if item.get_property::<bool>("Locked").map_err(fail)? {
        return Err(Error::Backend);
    }
    if input.is_some() {
        let prompt: OwnedObjectPath = item.call("Delete", &()).map_err(fail)?;
        if prompt.as_str() != "/" {
            return Err(Error::Backend);
        }
        return Ok(Default::default());
    }
    let (_, _, data, _): (OwnedObjectPath, Vec<u8>, Vec<u8>, String) =
        item.call("GetSecret", &(&session,)).map_err(fail)?;
    Ok(Zeroizing::new(data))
}
