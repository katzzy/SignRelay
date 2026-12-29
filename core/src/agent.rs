//! One process per unlocked key. Only sign, ping and stop cross the socket.
use crate::{Error, LIMIT, Password, Profile, Result, Store, command, gpg::Signature, read, save};
use secrecy::ExposeSecret;
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::Stdio,
    thread,
    time::Duration,
};
use zeroize::Zeroizing;
#[cfg(unix)]
#[path = "unix.rs"]
mod ipc;
#[cfg(windows)]
#[path = "windows.rs"]
mod ipc;
const PING: u8 = 0;
const SIGN: u8 = 1;
const STOP: u8 = 2;
pub fn isolate_stdio() {
    #[cfg(windows)]
    ipc::isolate_stdio();
}
fn marker(s: &Store, p: &Profile) -> PathBuf {
    s.root.join(format!("{}.pid", p.id))
}
fn send(w: &mut impl Write, b: &[u8]) -> Result<()> {
    w.write_all(&(b.len() as u32).to_be_bytes())?;
    w.write_all(b)?;
    w.flush()?;
    Ok(())
}
fn receive(r: &mut impl Read, max: usize) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > max {
        return Err(Error::Invalid);
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b)?;
    Ok(b)
}
fn request(s: &Store, p: &Profile, op: u8, data: &[u8]) -> Result<Vec<u8>> {
    let pid = read(&marker(s, p)).map_err(|_| Error::Locked)?;
    let mut pipe = ipc::connect(&p.id, pid, p.timeout()).map_err(|_| Error::Locked)?;
    pipe.write_all(p.id.as_bytes())?;
    pipe.write_all(&[op])?;
    send(&mut pipe, data)?;
    let answer = receive(&mut pipe, 1 << 20)?;
    if answer.is_empty() {
        return Err(Error::Gpg);
    }
    Ok(answer)
}
pub fn running(s: &Store, p: &Profile) -> bool {
    request(s, p, PING, &[]).is_ok()
}
pub fn sign(s: &Store, p: &Profile, data: &[u8]) -> Result<Signature> {
    Ok(serde_json::from_slice(&request(s, p, SIGN, data)?)?)
}
pub fn stop(s: &Store, p: &Profile) -> Result<()> {
    let file = marker(s, p);
    if !file.try_exists()? {
        return Ok(());
    }
    match request(s, p, STOP, &[]) {
        Ok(_) => {
            for _ in 0..100 {
                if !file.exists() {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(20))
            }
            Err(Error::Timeout)
        }
        Err(Error::Locked) => {
            let _guard = crate::lock_file(&file.with_extension("running"))?;
            fs::remove_file(file)?;
            ipc::cleanup(&p.id);
            Ok(())
        }
        Err(e) => Err(e),
    }
}
pub fn start(s: &Store, p: &Profile, pw: &Password) -> Result<()> {
    stop(s, p)?;
    // A crash before publishing the PID can leave a socket but no marker.
    {
        let _guard = crate::lock_file(&marker(s, p).with_extension("running"))?;
        ipc::cleanup(&p.id);
    }
    let mut cmd = command(std::env::current_exe()?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x00000008 | 0x00000200);
    }
    let mut child = cmd
        .arg("__serve")
        .current_dir(&s.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdin.take().unwrap();
    send(&mut pipe, &serde_json::to_vec(p)?)?;
    send(&mut pipe, pw.expose_secret())?;
    drop(pipe);
    for _ in 0..150 {
        if child.try_wait()?.is_some() {
            return Err(Error::Backend);
        }
        if running(s, p) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20))
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(Error::Timeout)
}
pub fn serve(s: &Store) -> Result<()> {
    // Avoid keeping secret bytes in Rust's process-wide buffered stdin.
    #[cfg(unix)]
    let mut input = {
        use std::os::fd::AsFd;
        fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?)
    };
    #[cfg(windows)]
    let mut input = {
        use std::os::windows::io::AsHandle;
        fs::File::from(std::io::stdin().as_handle().try_clone_to_owned()?)
    };
    let p: Profile = serde_json::from_slice(&receive(&mut input, 65536)?)?;
    if p.id.len() != 64 || !p.id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Invalid);
    }
    let pw = crate::password(Zeroizing::new(receive(&mut input, 4096)?))?;
    drop(input);
    ipc::protect(pw.expose_secret());
    let file = marker(s, &p);
    let _guard = crate::lock_file(&file.with_extension("running"))?;
    let mut listener = ipc::Listener::new(&p.id)?;
    save(&file, &std::process::id())?;
    let (tx, rx) = std::sync::mpsc::sync_channel(16);
    thread::spawn(move || {
        while let Ok(pipe) = listener.accept() {
            if tx.send(pipe).is_err() {
                break;
            }
        }
    });
    for mut pipe in rx {
        let Ok((op, data)) = message(&mut pipe, &p.id) else {
            continue;
        };
        let answer = match op {
            STOP => {
                let _ = send(&mut pipe, b"ok");
                break;
            }
            PING => b"ok".to_vec(),
            SIGN => p
                .tool
                .sign(&p.key, &pw, &data, p.timeout())
                .and_then(|sig| Ok(serde_json::to_vec(&sig)?))
                .unwrap_or_default(),
            _ => continue,
        };
        let _ = send(&mut pipe, &answer);
    }
    drop(pw);
    ipc::cleanup(&p.id);
    fs::remove_file(file)?;
    Ok(())
}
fn message(pipe: &mut impl Read, id: &str) -> Result<(u8, Vec<u8>)> {
    let mut header = [0; 65];
    pipe.read_exact(&mut header)?;
    if header[..64] != *id.as_bytes() {
        return Err(Error::Invalid);
    }
    Ok((header[64], receive(pipe, LIMIT)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_overlong_and_truncated_frames() {
        assert!(receive(&mut &u32::MAX.to_be_bytes()[..], LIMIT).is_err());
        assert!(receive(&mut &b"\x00\x00\x00\x02x"[..], LIMIT).is_err());
    }
    #[test]
    fn rejects_wrong_capability() {
        let mut data = vec![b'b'; 64];
        data.push(PING);
        data.extend([0; 4]);
        assert!(message(&mut data.as_slice(), &"a".repeat(64)).is_err());
    }
}
