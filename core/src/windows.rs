use crate::{Error, Result, digest};
use std::{
    fs::File,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    ptr::null_mut,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::*, SECURITY_ATTRIBUTES},
    Storage::FileSystem::*,
    System::Pipes::*,
};
fn name(id: &str) -> String {
    format!(r"\\.\pipe\SignRelay-{}", digest(id.as_bytes()))
}
pub fn cleanup(_: &str) {}
pub fn isolate_stdio() {
    use std::io;
    // A launching IDE can supply inheritable pipe handles. Even with Stdio::null,
    // a background child would keep the launcher's capture pipes open.
    for h in [
        io::stdin().as_raw_handle(),
        io::stdout().as_raw_handle(),
        io::stderr().as_raw_handle(),
    ] {
        unsafe {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
        }
    }
}
pub fn protect(b: &[u8]) {
    unsafe {
        windows_sys::Win32::System::Memory::VirtualLock(b.as_ptr().cast(), b.len());
    }
}
pub fn connect(id: &str, pid: u32, _t: Duration) -> Result<File> {
    let path = name(id);
    for _ in 0..40 {
        match File::options()
            .read(true)
            .write(true)
            .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
            .open(&path)
        {
            Ok(f) => {
                let mut other = 0;
                if unsafe { GetNamedPipeServerProcessId(f.as_raw_handle(), &mut other) } == 0
                    || other != pid
                {
                    return Err(Error::Locked);
                }
                return Ok(f);
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::Timeout)
}
fn create(id: &str, first: bool) -> Result<File> {
    let wide = |x: String| x.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut sd = null_mut();
    // Protected DACL: grant access to the object owner only.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide("D:P(A;;GA;;;OW)".into()).as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            null_mut(),
        ) == 0
        {
            return Err(Error::Backend);
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let flags = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        let h = CreateNamedPipeW(
            wide(name(id)).as_ptr(),
            flags,
            PIPE_REJECT_REMOTE_CLIENTS,
            255,
            65536,
            65536,
            1000,
            &sa,
        );
        LocalFree(sd);
        if h == INVALID_HANDLE_VALUE {
            return Err(Error::Backend);
        }
        Ok(File::from_raw_handle(h))
    }
}
pub struct Listener {
    pipe: File,
    id: String,
}
impl Listener {
    pub fn new(id: &str) -> Result<Self> {
        Ok(Self {
            pipe: create(id, true)?,
            id: id.to_string(),
        })
    }
    pub fn accept(&mut self) -> Result<File> {
        if unsafe { ConnectNamedPipe(self.pipe.as_raw_handle(), null_mut()) } == 0
            && std::io::Error::last_os_error().raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32)
        {
            return Err(Error::Backend);
        }
        Ok(std::mem::replace(&mut self.pipe, create(&self.id, false)?))
    }
}
