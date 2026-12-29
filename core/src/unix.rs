use crate::{Error, Result, digest};
use std::{
    os::unix::{
        io::AsRawFd,
        net::{UnixListener, UnixStream},
    },
    time::Duration,
};
fn name(id: &str) -> String {
    format!("/tmp/signrelay-{}.sock", &digest(id.as_bytes())[..48])
}
pub fn cleanup(id: &str) {
    let _ = std::fs::remove_file(name(id));
}
fn check(stream: UnixStream, t: Duration) -> Result<UnixStream> {
    let fd = stream.as_raw_fd();
    #[cfg(target_os = "linux")]
    unsafe {
        let mut peer: libc::ucred = std::mem::zeroed();
        let mut len = std::mem::size_of_val(&peer) as libc::socklen_t;
        if libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(),
            &mut len,
        ) != 0
            || peer.uid != libc::geteuid()
        {
            return Err(Error::Locked);
        }
    }
    #[cfg(target_os = "macos")]
    unsafe {
        let (mut uid, mut gid) = (0, 0);
        if libc::getpeereid(fd, &mut uid, &mut gid) != 0 || uid != libc::geteuid() {
            return Err(Error::Locked);
        }
    }
    stream.set_read_timeout(Some(t))?;
    stream.set_write_timeout(Some(t))?;
    Ok(stream)
}
pub fn connect(id: &str, _pid: u32, t: Duration) -> Result<UnixStream> {
    check(UnixStream::connect(name(id))?, t)
}
pub struct Listener(UnixListener);
impl Listener {
    pub fn new(id: &str) -> Result<Self> {
        unsafe {
            libc::umask(0o077);
        }
        Ok(Self(UnixListener::bind(name(id))?))
    }
    pub fn accept(&mut self) -> Result<UnixStream> {
        loop {
            let (s, _) = self.0.accept()?;
            if let Ok(s) = check(s, Duration::from_secs(5)) {
                return Ok(s);
            }
        }
    }
}
pub fn protect(b: &[u8]) {
    unsafe {
        libc::mlock(b.as_ptr().cast(), b.len());
        let lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &lim);
        #[cfg(target_os = "linux")]
        libc::prctl(libc::PR_SET_DUMPABLE, 0);
    }
}
