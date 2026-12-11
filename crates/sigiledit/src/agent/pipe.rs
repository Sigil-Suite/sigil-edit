// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows: the named pipe agents reach the app over (12.1).
//!
//! The standard library cannot create a named pipe, nor give one an access
//! list, so this module calls Windows for both; it is the app's only
//! `unsafe` code outside Slint's. Each instance of the pipe:
//!
//! - lets in the user's own account alone: its access list is protected
//!   (it inherits nothing) and holds one entry, which allows the user's
//!   account, by its SID, and nobody else;
//! - refuses remote clients (`PIPE_REJECT_REMOTE_CLIENTS`): the pipe is
//!   reachable only from this machine;
//! - is a byte stream, as a socket is.
//!
//! Each time the app starts listening, it names the pipe at random and
//! writes the name to the user's name file only once the pipe exists
//! ([`sigiledit_mcp::pipe_name`]); the file is removed when it stops. The
//! bridge reads the name there and opens the pipe as a file
//! ([`sigiledit_mcp::Endpoint`]), so another account, which cannot read
//! the file, cannot create the pipe first and pose as SigilEdit. The first
//! instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so the app
//! never shares a name some other process made. While it listens, the app
//! holds the name file open so that nobody else can write it; the bridge
//! trusts only a held file, so a file a crashed copy left behind is never
//! used, and is replaced with a new name. While another copy of SigilEdit
//! holds the file, this one does not listen, and leaves the file alone.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::null_mut;
use std::sync::Mutex;

use sigiledit_mcp::pipe_name::{self, NameFile, Published};
use sigiledit_mcp::transport::{Listener, Stream};
use sigiledit_mcp::{Endpoint, Transport};
use windows_sys::Win32::Foundation::{
    ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The pipe's buffer each way, in bytes.
const BUFFER: u32 = 64 * 1024;

/// The app's named pipe, its random name written to a name file.
pub struct PipeTransport {
    file: NameFile,
    /// The pipe's name while it listens.
    current: Mutex<Option<String>>,
}

impl PipeTransport {
    /// The pipe whose name is written to `file`.
    pub fn new(file: NameFile) -> Self {
        Self {
            file,
            current: Mutex::default(),
        }
    }
}

impl Transport for PipeTransport {
    /// Refused when another copy of SigilEdit holds the name file;
    /// otherwise creates a pipe with a new random name, then writes the
    /// name to the file and holds it.
    fn listen(&self) -> io::Result<Box<dyn Listener>> {
        let descriptor = Descriptor::for_user()?;
        let (first, published) =
            pipe_name::claim(&self.file, |name| create(&wide(name), true, &descriptor))?;
        let name = published.name().to_owned();
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = Some(name.clone());
        Ok(Box::new(PipeListener {
            name: wide(&name),
            descriptor,
            next: Mutex::new(Some(first)),
            _published: published,
        }))
    }

    /// Opens the pipe it listens on, or else the pipe the name file names,
    /// as the bridge does.
    fn connect(&self) -> io::Result<Stream> {
        let current = self
            .current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match current.or_else(|| self.file.read()) {
            Some(name) => Endpoint::new(name).connect(),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "SigilEdit is not listening for agents",
            )),
        }
    }

    fn describe(&self) -> String {
        format!("the named pipe named in {}", self.file.path().display())
    }
}

/// The pipe listening: the instance the next client connects to. Dropping
/// it removes the name file.
struct PipeListener {
    name: Vec<u16>,
    descriptor: Descriptor,
    next: Mutex<Option<OwnedHandle>>,
    _published: Published,
}

impl Listener for PipeListener {
    /// Waits for a client on the waiting instance, then creates the next
    /// one, and gives the connected instance as a stream.
    fn accept(&self) -> io::Result<Stream> {
        let waiting = self.next.lock().unwrap_or_else(|e| e.into_inner()).take();
        let instance = match waiting {
            Some(instance) => instance,
            None => create(&self.name, false, &self.descriptor)?,
        };
        // SAFETY: `instance` is an open pipe handle, waited on without
        // overlapped I/O.
        let connected = unsafe { ConnectNamedPipe(instance.as_raw_handle(), null_mut()) };
        let error = io::Error::last_os_error();
        let next = create(&self.name, false, &self.descriptor);
        *self.next.lock().unwrap_or_else(|e| e.into_inner()) = next.ok();
        if connected == 0 && error.raw_os_error() != Some(ERROR_PIPE_CONNECTED as i32) {
            return Err(error);
        }
        Ok(Box::new(File::from(instance)))
    }
}

/// A security descriptor Windows allocated, freed when dropped.
struct Descriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is memory of its own, from `LocalAlloc`, which
// any thread may read and free.
unsafe impl Send for Descriptor {}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by Windows with `LocalAlloc`, freed once.
        unsafe { LocalFree(self.0) };
    }
}

impl Descriptor {
    /// The descriptor of [`sddl`] for the user this process runs as.
    fn for_user() -> io::Result<Self> {
        let text = wide(&sddl(&user_sid()?));
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `text` is a NUL-terminated wide string; Windows writes
        // the descriptor's address, which `Descriptor` frees.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

/// The pipe's security descriptor, in Windows' SDDL: a protected access
/// list (`D:P`) with one entry, allowing (`A`) all access (`GA`) to the
/// account `sid`, and to nobody else.
pub fn sddl(sid: &str) -> String {
    format!("D:P(A;;GA;;;{sid})")
}

/// The SID of the user this process runs as, such as `S-1-5-21-…`.
pub fn user_sid() -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: the current process's pseudo-handle needs no closing; Windows
    // writes the token's handle, which `OwnedHandle` closes.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `token` was just opened, and is closed once.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut size = 0u32;
    // SAFETY: asks for the size only.
    unsafe { GetTokenInformation(token.as_raw_handle(), TokenUser, null_mut(), 0, &mut size) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    // u64s, so the TOKEN_USER Windows writes at its start is aligned.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: `buffer` holds at least `size` bytes.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast::<c_void>(),
            size,
            &mut size,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Windows wrote a TOKEN_USER at the buffer's start, whose SID
    // points into the buffer, which lives until the end of this function.
    unsafe { sid_string((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid) }
}

/// The SID at `sid` in its standard form, `S-1-…`: never an SDDL alias
/// such as `LA`.
///
/// # Safety
///
/// `sid` must point to a valid SID.
unsafe fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` is valid, as the caller promises; Windows writes a
    // string it allocated.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `text` is a NUL-terminated wide string from Windows, read
    // once and freed once.
    Ok(unsafe {
        let string = from_wide(text);
        LocalFree(text.cast());
        string
    })
}

/// Creates one instance of the pipe `name`, with `descriptor`; the first
/// fails when the pipe exists already.
fn create(name: &[u16], first: bool, descriptor: &Descriptor) -> io::Result<OwnedHandle> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let mode = if first {
        PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
    } else {
        PIPE_ACCESS_DUPLEX
    };
    // SAFETY: `name` is a NUL-terminated wide string and `attributes`
    // points to a valid descriptor, both alive for the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            &attributes,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new handle, closed once by `OwnedHandle`.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// `text` as a NUL-terminated wide string.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The NUL-terminated wide string at `text`.
///
/// # Safety
///
/// `text` must point to a NUL-terminated wide string.
unsafe fn from_wide(text: *const u16) -> String {
    let mut len = 0;
    // SAFETY: the string ends at its NUL, as the caller promises.
    unsafe {
        while *text.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

/// An access list's entry type that allows (`ACCESS_ALLOWED_ACE_TYPE`, in
/// windows-sys only under a feature the app needs for nothing else).
#[cfg(test)]
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

/// An access list, read from a security descriptor.
#[cfg(test)]
#[derive(Debug)]
struct AccessList {
    /// Whether it is protected: it inherits nothing.
    protected: bool,
    /// Its entries, in order.
    entries: Vec<Entry>,
}

/// One entry of an access list.
#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    /// Its type, such as [`ACCESS_ALLOWED_ACE_TYPE`].
    kind: u8,
    /// Its flags, such as how it is inherited.
    flags: u8,
    /// The access it allows, for an allowing entry; 0 for any other.
    mask: u32,
    /// The SID it allows, in the form `S-1-…`, for an allowing entry.
    sid: Option<String>,
}

/// The access list of the pipe instance `handle`, read entry by entry, so
/// that its SIDs come in their standard form: the SDDL Windows writes for
/// it names some accounts by an alias instead, such as `LA` for the
/// built-in Administrator. An error when the pipe has no access list,
/// which would let everyone in.
#[cfg(test)]
fn access_list(handle: &OwnedHandle) -> io::Result<AccessList> {
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetSecurityDescriptorControl,
        SE_DACL_PROTECTED,
    };

    let mut list: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `handle` is open; Windows allocates the descriptor, which
    // `Descriptor` frees, and points `list` into it.
    let error = unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut list,
            null_mut(),
            &mut descriptor,
        )
    };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    let descriptor = Descriptor(descriptor);
    if list.is_null() {
        return Err(io::Error::other("no access list: everyone is let in"));
    }
    let mut control = 0u16;
    let mut revision = 0u32;
    // SAFETY: `descriptor` is valid.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut size = ACL_SIZE_INFORMATION::default();
    // SAFETY: `list` points into `descriptor`, which lives until the end of
    // this function; `size` is the structure this class of information
    // fills.
    let read = unsafe {
        GetAclInformation(
            list,
            (&raw mut size).cast::<c_void>(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    };
    if read == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut entries = Vec::new();
    for index in 0..size.AceCount {
        let mut ace: *mut c_void = null_mut();
        // SAFETY: `list` is valid and `index` is below its count of entries.
        if unsafe { GetAce(list, index, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: every entry starts with its header.
        let header = unsafe { *ace.cast::<ACE_HEADER>() };
        let (mask, sid) = if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
            let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
            // SAFETY: an allowing entry is an ACCESS_ALLOWED_ACE, whose SID
            // starts at `SidStart` and runs to the entry's end.
            let (mask, sid) =
                unsafe { ((*ace).Mask, sid_string((&raw mut (*ace).SidStart).cast())) };
            (mask, Some(sid?))
        } else {
            (0, None)
        };
        entries.push(Entry {
            kind: header.AceType,
            flags: header.AceFlags,
            mask,
            sid,
        });
    }
    Ok(AccessList {
        protected: control & SE_DACL_PROTECTED != 0,
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    fn endpoint(test: &str) -> Endpoint {
        Endpoint::new(format!(
            r"\\.\pipe\sigiledit-test-{test}-{}",
            std::process::id()
        ))
    }

    fn name_file(test: &str) -> NameFile {
        let dir =
            std::env::temp_dir().join(format!("sigiledit-pipe-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        NameFile::new(dir.join(pipe_name::NAME_FILE))
    }

    // @req-12.1 @unit: the pipe's access list lets in the user's own
    // account alone: protected, one entry, allowing all access to the
    // user's SID. The SIDs are compared in their standard form, so the
    // check holds for any account, the built-in Administrator included.
    #[test]
    fn the_pipe_lets_in_the_user_alone() {
        use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;

        let sid = user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert_eq!(sddl(&sid), format!("D:P(A;;GA;;;{sid})"));
        let descriptor = Descriptor::for_user().unwrap();
        let name = wide(&endpoint("acl").path().to_string_lossy());
        let instance = create(&name, true, &descriptor).unwrap();
        let list = access_list(&instance).unwrap();
        assert!(list.protected, "protected: {list:?}");
        // All access (`GA`) is mapped, for a pipe, to the file rights.
        let user_alone = Entry {
            kind: ACCESS_ALLOWED_ACE_TYPE,
            flags: 0,
            mask: FILE_ALL_ACCESS,
            sid: Some(sid),
        };
        assert_eq!(list.entries, [user_alone], "one entry, the user's");
        // The name is taken: a second first instance is refused.
        assert!(create(&name, true, &descriptor).is_err());
    }

    // @req-12.1 @unit: the pipe's random name is written to the name file
    // once it listens, a client finds it there and talks both ways, a
    // second copy does not listen nor touch the file, and the file is
    // removed when the pipe stops.
    #[test]
    fn a_client_connects_through_the_pipe() {
        let file = name_file("connect");
        let transport = PipeTransport::new(file.clone());
        let listener = transport.listen().unwrap();
        let name = file.read().expect("the name is written");
        assert!(pipe_name::is_pipe_name(&name), "{name}");
        let second = PipeTransport::new(file.clone()).listen().err().unwrap();
        assert_eq!(second.kind(), io::ErrorKind::AddrInUse);
        assert_eq!(file.read().as_deref(), Some(name.as_str()));
        let client = std::thread::spawn({
            let endpoint = Endpoint::new(&name);
            move || {
                let mut stream = endpoint.connect().unwrap();
                writeln!(stream, "hello").unwrap();
                stream.flush().unwrap();
                stream
            }
        });
        let accepted = (0..5)
            .find_map(|_| listener.accept().ok())
            .expect("the client is accepted");
        let stream = client.join().unwrap();
        let mut line = String::new();
        BufReader::new(accepted).read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "hello");
        drop(stream);
        drop(listener);
        assert_eq!(file.read(), None, "the name file is removed");
        let _ = std::fs::remove_dir_all(file.path().parent().unwrap());
    }
}
