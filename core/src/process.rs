use crate::{Error, Result};
use std::{
    ffi::OsStr,
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;
use zeroize::Zeroizing;

pub fn command(name: impl AsRef<OsStr>) -> Command {
    let mut c = Command::new(name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c.env_remove("GPG_TTY");
    c
}
pub struct Output {
    pub ok: bool,
    pub out: Zeroizing<Vec<u8>>,
    pub err: Vec<u8>,
}
pub fn run(c: &mut Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Result<Output> {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let write = thread::spawn(move || stdin.write_all(&input));
    let out = thread::spawn(move || {
        // Avoid reallocating plaintext buffers returned by systemd-creds.
        let mut buf = Zeroizing::new(Vec::with_capacity(8192));
        stdout.take(8 << 20).read_to_end(&mut buf).map(|_| buf)
    });
    let err = thread::spawn(move || {
        let mut buf = Vec::new();
        stderr.take(1 << 20).read_to_end(&mut buf).map(|_| buf)
    });
    let status = match child.wait_timeout(timeout) {
        Ok(Some(status)) => status,
        x => {
            let _ = child.kill();
            let _ = child.wait();
            x?;
            return Err(Error::Timeout);
        }
    };
    let written = write.join().map_err(|_| Error::Invalid)?;
    if status.success() {
        written?
    }
    Ok(Output {
        ok: status.success(),
        out: out.join().map_err(|_| Error::Invalid)??,
        err: err.join().map_err(|_| Error::Invalid)??,
    })
}
