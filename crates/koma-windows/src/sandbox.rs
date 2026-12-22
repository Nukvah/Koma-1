//! A child process that can do nothing but read the one file it was handed,
//! compute, and write to its two pipes.
//!
//! The parent ([`spawn`]) starts it with a token that opens nothing (every
//! group and the user only ever deny, and the one restricting SID is
//! "nobody"), in a job that caps its memory and CPU time, lets it start no
//! other process, and ends it when the parent goes. A process cannot load
//! its own DLLs with such a token, so its first thread borrows a wider one,
//! which it gives back in [`confine`] before it reads a byte of the file.
//! The file is its standard input, opened by the parent: it never needs to
//! open one.

#![allow(unsafe_code)]

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, CreateWellKnownSid, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx,
    GetTokenInformation, IsTokenRestricted, PSID, RevertToSelf, SECURITY_MAX_SID_SIZE,
    SID_AND_ATTRIBUTES, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
    TOKEN_ALL_ACCESS, TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    TOKEN_USER, TokenGroups, TokenImpersonation, TokenIntegrityLevel, TokenUser, WinNullSid,
    WinUntrustedLabelSid,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_PROCESS_MEMORY, JOB_OBJECT_LIMIT_PROCESS_TIME,
    JOBOBJECT_BASIC_UI_RESTRICTIONS, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::SystemServices::{SE_GROUP_INTEGRITY, SE_GROUP_LOGON_ID};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, DETACHED_PROCESS,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST,
    OpenProcessToken, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION,
    ProcessExtensionPointDisablePolicy, ProcessSystemCallDisablePolicy, ResumeThread,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, SetProcessMitigationPolicy, SetThreadToken,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

use crate::{done, wide};

/// A sandboxed child. Dropped, it is ended.
pub struct Child {
    process: OwnedHandle,
    /// Closing it ends the child.
    job: OwnedHandle,
}

/// What the child writes: its standard output and its standard error.
pub struct Pipes {
    pub stdout: File,
    pub stderr: File,
}

/// The exit code of a child ended by [`Child::kill`].
pub const KILLED: u32 = 0xC000_0001;

impl Child {
    /// Ends it now.
    pub fn kill(&self) {
        // SAFETY: a job handle this value owns.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), KILLED) };
    }

    /// Waits for its end: its exit code.
    pub fn wait(&self) -> io::Result<u32> {
        let mut code = 0;
        // SAFETY: a process handle this value owns, and a number to write to.
        unsafe {
            if WaitForSingleObject(self.process.as_raw_handle(), INFINITE) != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            done(GetExitCodeProcess(self.process.as_raw_handle(), &mut code))?;
        }
        Ok(code)
    }
}

/// Starts `program` with `args`, `stdin` as its standard input, at most
/// `memory` bytes and `cpu_seconds` of CPU time. Its own `main` must call
/// [`confine`] before it reads anything it does not trust.
pub fn spawn(
    program: &Path,
    args: &[OsString],
    stdin: &File,
    memory: u64,
    cpu_seconds: u64,
) -> io::Result<(Child, Pipes)> {
    let job = job(memory, cpu_seconds)?;
    let tokens = Tokens::make()?;
    // The child gets these three handles and no other of ours.
    let stdin = stdin.try_clone()?;
    let (stdout, child_out) = pipe()?;
    let (stderr, child_err) = pipe()?;
    let handles = [
        stdin.as_raw_handle(),
        child_out.as_raw_handle(),
        child_err.as_raw_handle(),
    ];
    for h in handles {
        // SAFETY: handles owned by this function.
        done(unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?;
    }
    let mut attributes = Attributes::handles(&handles)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = attributes.list();
    let mut line = command_line(program, args);
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    // Its whole environment: Windows' own DLLs look for this one.
    let mut environment: Vec<u16> = wide(join("SystemRoot=", &system));
    environment.push(0);
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every pointer is to a value that outlives the call; the
    // command line may be written to; the environment ends with two zeros.
    done(unsafe {
        CreateProcessAsUserW(
            tokens.nothing.as_raw_handle(),
            wide(program).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | DETACHED_PROCESS
                | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            wide(&system).as_ptr(),
            (&raw const startup).cast(),
            &mut info,
        )
    })?;
    // SAFETY: two handles just made for us, and no one else's.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
        )
    };
    // It has run nothing yet. In the job first: from then on it ends with
    // `child`, whatever fails.
    // SAFETY: handles owned here.
    let assigned =
        done(unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) });
    if let Err(e) = assigned {
        // SAFETY: as above.
        unsafe {
            windows_sys::Win32::System::Threading::TerminateProcess(process.as_raw_handle(), KILLED)
        };
        return Err(e);
    }
    let child = Child { process, job };
    let raw = thread.as_raw_handle();
    // SAFETY: handles owned here.
    unsafe {
        done(SetThreadToken(&raw, tokens.starting.as_raw_handle()))?;
        if ResumeThread(raw) == u32::MAX {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((child, Pipes { stdout, stderr }))
}

/// For the child, on its first thread, before it reads the file: gives back
/// the token it started with, and may do nothing more. Fails if it was not
/// started by [`spawn`].
pub fn confine() -> io::Result<()> {
    // Loaded and opened while it still can: the random numbers hash maps
    // are seeded with.
    std::hint::black_box(std::collections::hash_map::RandomState::new());
    // SAFETY: this process's own handles and token; the label outlives the
    // call that reads it.
    unsafe {
        let mut in_job = 0;
        done(IsProcessInJob(GetCurrentProcess(), null_mut(), &mut in_job))?;
        let mut token = null_mut();
        done(OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_ADJUST_DEFAULT,
            &mut token,
        ))?;
        let token = OwnedHandle::from_raw_handle(token);
        if in_job == 0 || IsTokenRestricted(token.as_raw_handle()) == 0 {
            return Err(io::Error::other("it was not started in a sandbox"));
        }
        // No writing to anything that has an integrity level at all.
        let mut sid = well_known(WinUntrustedLabelSid)?;
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid.as_mut_ptr().cast(),
                Attributes: SE_GROUP_INTEGRITY as u32,
            },
        };
        done(SetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            (&raw const label).cast(),
            size_of::<TOKEN_MANDATORY_LABEL>() as u32,
        ))?;
        done(RevertToSelf())?;
        // Fewer ways to the kernel. Extra to the token: a Windows without
        // one of them still has the rest. Not ProcessDynamicCodePolicy: the
        // RAR decoder's memory for PPMd comes from memmap2, which asks for it
        // executable before it makes it plain, and would be refused.
        for policy in [
            ProcessSystemCallDisablePolicy,
            ProcessExtensionPointDisablePolicy,
        ] {
            // Each is a set of flags whose lowest is "on".
            let on = 1u32;
            SetProcessMitigationPolicy(policy, (&raw const on).cast(), size_of::<u32>());
        }
    }
    Ok(())
}

fn job(memory: u64, cpu_seconds: u64) -> io::Result<OwnedHandle> {
    // SAFETY: no name and no attributes; the handle is ours alone.
    let job = unsafe {
        let h = CreateJobObjectW(null(), null());
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        OwnedHandle::from_raw_handle(h)
    };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_PROCESS_TIME;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    // In steps of 100 ns.
    limits.BasicLimitInformation.PerProcessUserTimeLimit =
        i64::try_from(cpu_seconds.saturating_mul(10_000_000)).unwrap_or(i64::MAX);
    limits.ProcessMemoryLimit = usize::try_from(memory).unwrap_or(usize::MAX);
    // Every restriction there is: the clipboard, the desktop, other windows.
    let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: 0xFF,
    };
    // SAFETY: each structure with its own size.
    unsafe {
        done(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        done(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectBasicUIRestrictions,
            (&raw const ui).cast(),
            size_of_val(&ui) as u32,
        ))?;
    }
    Ok(job)
}

/// A pipe: the end we read, and the end the child writes.
fn pipe() -> io::Result<(File, File)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    // SAFETY: two handles to write to, ours alone once made.
    unsafe {
        done(CreatePipe(&mut read, &mut write, null(), 1 << 16))?;
        Ok((File::from_raw_handle(read), File::from_raw_handle(write)))
    }
}

/// The child's two tokens, both made from ours.
struct Tokens {
    /// The process's: opens nothing.
    nothing: OwnedHandle,
    /// Its first thread's until [`confine`]: what we may open, without our
    /// privileges. Restricted too, by every SID it has: Windows lets a
    /// restricted process borrow no other kind.
    starting: OwnedHandle,
}

impl Tokens {
    fn make() -> io::Result<Self> {
        let mut own = null_mut();
        // SAFETY: this process's own handle; the token's is ours alone.
        let own = unsafe {
            done(OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ALL_ACCESS,
                &mut own,
            ))?;
            OwnedHandle::from_raw_handle(own)
        };
        let user = information(&own, TokenUser)?;
        let groups = information(&own, TokenGroups)?;
        // SAFETY: what Windows wrote for each class, in buffers aligned for
        // it that live to the end of this function.
        let sids: Vec<SID_AND_ATTRIBUTES> = unsafe {
            let user = &*user.as_ptr().cast::<TOKEN_USER>();
            let groups = &*groups.as_ptr().cast::<TOKEN_GROUPS>();
            let all = std::slice::from_raw_parts(
                (&raw const groups.Groups).cast::<SID_AND_ATTRIBUTES>(),
                groups.GroupCount as usize,
            );
            std::iter::once(user.User)
                .chain(all.iter().copied())
                // An integrity level is listed among the groups, and is not one.
                .filter(|s| s.Attributes & SE_GROUP_INTEGRITY as u32 == 0)
                .map(|s| SID_AND_ATTRIBUTES {
                    Sid: s.Sid,
                    Attributes: s.Attributes,
                })
                .collect()
        };
        let bare = |sids: &[SID_AND_ATTRIBUTES]| -> Vec<SID_AND_ATTRIBUTES> {
            sids.iter()
                .map(|s| SID_AND_ATTRIBUTES {
                    Sid: s.Sid,
                    Attributes: 0,
                })
                .collect()
        };
        let deny: Vec<SID_AND_ATTRIBUTES> = bare(&sids)
            .into_iter()
            .zip(&sids)
            // Windows keeps the session's own as it is.
            .filter(|(_, s)| s.Attributes & SE_GROUP_LOGON_ID as u32 != SE_GROUP_LOGON_ID as u32)
            .map(|(b, _)| b)
            .collect();
        let mut nobody = well_known(WinNullSid)?;
        let nobody = [SID_AND_ATTRIBUTES {
            Sid: nobody.as_mut_ptr().cast(),
            Attributes: 0,
        }];
        let nothing = restricted(&own, &deny, &nobody)?;
        let starting = restricted(&own, &[], &bare(&sids))?;
        let mut borrowed = null_mut();
        // SAFETY: a token owned here; the new one is ours alone.
        let starting = unsafe {
            done(DuplicateTokenEx(
                starting.as_raw_handle(),
                TOKEN_ALL_ACCESS,
                null(),
                SecurityImpersonation,
                TokenImpersonation,
                &mut borrowed,
            ))?;
            OwnedHandle::from_raw_handle(borrowed)
        };
        Ok(Self { nothing, starting })
    }
}

fn restricted(
    own: &OwnedHandle,
    deny: &[SID_AND_ATTRIBUTES],
    restrict: &[SID_AND_ATTRIBUTES],
) -> io::Result<OwnedHandle> {
    let mut made = null_mut();
    let or_null = |s: &[SID_AND_ATTRIBUTES]| if s.is_empty() { null() } else { s.as_ptr() };
    // SAFETY: lists with their lengths, whose SIDs the callers keep alive.
    unsafe {
        done(CreateRestrictedToken(
            own.as_raw_handle(),
            DISABLE_MAX_PRIVILEGE,
            deny.len() as u32,
            or_null(deny),
            0,
            null(),
            restrict.len() as u32,
            or_null(restrict),
            &mut made,
        ))?;
        Ok(OwnedHandle::from_raw_handle(made))
    }
}

/// What a token says of itself; in `u64`s, to be aligned for any of it.
fn information(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut len = 0;
    // SAFETY: first asked for its length, then given a buffer that long.
    unsafe {
        GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut len);
        let mut out = vec![0u64; (len as usize).div_ceil(8).max(1)];
        done(GetTokenInformation(
            token.as_raw_handle(),
            class,
            out.as_mut_ptr().cast(),
            (out.len() * 8) as u32,
            &mut len,
        ))?;
        Ok(out)
    }
}

fn well_known(kind: i32) -> io::Result<Vec<u64>> {
    let mut len = SECURITY_MAX_SID_SIZE;
    let mut sid = vec![0u64; (len as usize).div_ceil(8)];
    let to: PSID = sid.as_mut_ptr().cast();
    // SAFETY: a buffer as long as the longest SID.
    done(unsafe { CreateWellKnownSid(kind, null_mut(), to, &mut len) })?;
    Ok(sid)
}

/// The list naming the handles a child inherits.
struct Attributes(Vec<u64>);

impl Attributes {
    /// `handles` must outlive the start of the child.
    fn handles(handles: &[HANDLE]) -> io::Result<Self> {
        let mut len = 0;
        // SAFETY: first asked for its length, then given a buffer that long.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut len);
            let mut list = vec![0u64; len.div_ceil(8).max(1)];
            done(InitializeProcThreadAttributeList(
                list.as_mut_ptr().cast(),
                1,
                0,
                &mut len,
            ))?;
            let mut made = Self(list);
            done(UpdateProcThreadAttribute(
                made.list(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles),
                null_mut(),
                null(),
            ))?;
            Ok(made)
        }
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: a list made by `handles`.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn join(a: &str, b: &OsStr) -> OsString {
    let mut s = OsString::from(a);
    s.push(b);
    s
}

/// One line from the program and its arguments, quoted as every program
/// reads them back (`CommandLineToArgvW`).
fn command_line(program: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    for arg in std::iter::once(program.as_os_str()).chain(args.iter().map(OsString::as_os_str)) {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        quote(&wide(arg), &mut line);
    }
    line.push(0);
    line
}

/// `arg` (ended by a zero) in quotes: a quote in it, and the backslashes
/// before a quote, each get a backslash.
fn quote(arg: &[u16], line: &mut Vec<u16>) {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    line.push(QUOTE);
    let mut slashes = 0;
    for &c in arg.iter().take_while(|c| **c != 0) {
        if c == QUOTE {
            line.extend(std::iter::repeat_n(SLASH, slashes + 1));
        }
        slashes = if c == SLASH { slashes + 1 } else { 0 };
        line.push(c);
    }
    line.extend(std::iter::repeat_n(SLASH, slashes));
    line.push(QUOTE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_are_quoted() {
        let said = |a: &str| {
            let mut line = Vec::new();
            quote(&wide(a), &mut line);
            String::from_utf16(&line).unwrap()
        };
        assert_eq!(said("a b"), r#""a b""#);
        assert_eq!(said(r"C:\a\"), r#""C:\a\\""#);
        assert_eq!(said(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(said(""), r#""""#);
    }
}
