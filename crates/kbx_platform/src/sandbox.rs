//! Running code that is not trusted in a process of its own: what it gives
//! up before that code runs (`confine`), the leash its parent keeps
//! (`Leash`), and a private way to talk (`take_stdout`).

use std::fs::File;
use std::process::Child;

#[cfg(windows)]
mod sys {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    type Handle = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct JobLimits {
        process_time: i64,
        job_time: i64,
        flags: u32,
        min_set: usize,
        max_set: usize,
        processes: u32,
        affinity: usize,
        priority: u32,
        scheduling: u32,
        io: [u64; 6],
        process_memory: usize,
        job_memory: usize,
        peaks: [usize; 2],
    }
    const _: () = assert!(size_of::<JobLimits>() == 144);
    const LIMIT_PROCESSES: u32 = 0x8;
    const LIMIT_MEMORY: u32 = 0x100;
    const DIE_ON_EXCEPTION: u32 = 0x400;
    const KILL_ON_CLOSE: u32 = 0x2000;
    /// Most memory of a confined process.
    const MEMORY: usize = 2 << 30;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn DuplicateHandle(
            from: Handle,
            h: Handle,
            to: Handle,
            copy: *mut Handle,
            access: u32,
            inherit: i32,
            options: u32,
        ) -> i32;
        fn GetStdHandle(which: u32) -> Handle;
        fn SetStdHandle(which: u32, h: Handle) -> i32;
        fn SetErrorMode(mode: u32) -> u32;
        fn CreateJobObjectW(security: *const c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
    }
    const SAME_ACCESS: u32 = 2;
    // The C library the standard library of Rust already links.
    unsafe extern "C" {
        fn _dup2(from: i32, to: i32) -> i32;
    }
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn SetTokenInformation(token: Handle, class: i32, info: *const c_void, len: u32) -> i32;
        fn AdjustTokenPrivileges(
            token: Handle,
            disable_all: i32,
            new: *const c_void,
            len: u32,
            old: *mut c_void,
            used: *mut u32,
        ) -> i32;
    }
    const STD_OUTPUT: u32 = -11i32 as u32;
    const STD_ERROR: u32 = -12i32 as u32;

    fn failed(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    /// Low integrity: the files, registry and windows of the user are read
    /// only from now on, and no privilege is left.
    pub fn confine() -> Result<(), String> {
        const ADJUST: u32 = 0x20 | 0x80 | 0x8; // privileges, default, query
        const INTEGRITY_LEVEL: i32 = 25;
        #[repr(C)]
        struct Label {
            sid: *const u8,
            attributes: u32,
        }
        // S-1-16-4096, "low mandatory level".
        let sid: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 16, 0, 0x10, 0, 0];
        let label = Label {
            sid: sid.as_ptr(),
            attributes: 0x20,
        };
        // SAFETY: structures as documented; the token is closed.
        unsafe {
            // No "stopped working" windows: a crash is the parent's business.
            SetErrorMode(0x1 | 0x2);
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), ADJUST, &mut token) == 0 {
                return Err(failed("OpenProcessToken"));
            }
            let ok = AdjustTokenPrivileges(
                token,
                1,
                std::ptr::null(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) != 0
                && SetTokenInformation(
                    token,
                    INTEGRITY_LEVEL,
                    &label as *const Label as *const c_void,
                    (size_of::<Label>() + sid.len()) as u32,
                ) != 0;
            let r = if ok {
                Ok(())
            } else {
                Err(failed("lowering the integrity level"))
            };
            CloseHandle(token);
            r
        }
    }

    /// A job: the process in it starts no others, has a limit of memory, and
    /// dies when the job is closed, which Windows does if the game crashes.
    pub struct Leash(#[allow(dead_code)] OwnedHandle);

    impl Leash {
        pub fn new(child: &Child) -> Result<Leash, String> {
            let limits = JobLimits {
                flags: LIMIT_PROCESSES | LIMIT_MEMORY | DIE_ON_EXCEPTION | KILL_ON_CLOSE,
                processes: 1,
                process_memory: MEMORY,
                ..JobLimits::default()
            };
            let everything: u32 = 0xFF; // clipboard, desktop, other windows...
            // SAFETY: sizes match the classes; the handle is owned from the start.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Err(failed("CreateJobObject"));
                }
                let leash = Leash(OwnedHandle::from_raw_handle(job));
                let ok = SetInformationJobObject(
                    job,
                    9,
                    &limits as *const JobLimits as *const c_void,
                    size_of::<JobLimits>() as u32,
                ) != 0
                    && SetInformationJobObject(
                        job,
                        4,
                        &everything as *const u32 as *const c_void,
                        4,
                    ) != 0
                    && AssignProcessToJobObject(job, child.as_raw_handle()) != 0;
                if ok {
                    Ok(leash)
                } else {
                    Err(failed("limiting the process"))
                }
            }
        }
    }

    pub fn take_stdout() -> std::io::Result<File> {
        // SAFETY: plain handles; the copy is owned by the file. Everybody else
        // gets stderr: those who ask Windows, and those who use the shared C
        // library, which keeps its own table of files.
        unsafe {
            let (me, mut copy) = (GetCurrentProcess(), std::ptr::null_mut());
            if DuplicateHandle(
                me,
                GetStdHandle(STD_OUTPUT),
                me,
                &mut copy,
                0,
                0,
                SAME_ACCESS,
            ) == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            let file = File::from_raw_handle(copy);
            _dup2(2, 1);
            if SetStdHandle(STD_OUTPUT, GetStdHandle(STD_ERROR)) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(file)
        }
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::os::fd::FromRawFd;

    unsafe extern "C" {
        fn dup(fd: i32) -> i32;
        fn dup2(from: i32, to: i32) -> i32;
    }

    pub fn confine() -> Result<(), String> {
        kbx_native::confine::confine().map_err(|e| std::io::Error::from_raw_os_error(e).to_string())
    }

    /// Nothing to hold: `confine` asked the kernel for all of it.
    pub struct Leash;

    impl Leash {
        pub fn new(_: &Child) -> Result<Leash, String> {
            Ok(Leash)
        }
    }

    pub fn take_stdout() -> std::io::Result<File> {
        // SAFETY: plain descriptors; the copy is owned by the file.
        unsafe {
            let copy = dup(1);
            if copy < 0 || dup2(2, 1) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(File::from_raw_fd(copy))
        }
    }
}

/// What the parent keeps on a confined process. Dropping it ends the process
/// where the system can do that.
pub struct Leash(#[allow(dead_code)] sys::Leash);

impl Leash {
    pub fn new(child: &Child) -> Result<Leash, String> {
        sys::Leash::new(child).map(Leash)
    }
}

/// Gives up, for this whole process and for good, all that code of others
/// could do harm with: writing files, and (by itself or with its `Leash`)
/// starting programs; on Linux the network too.
pub fn confine() -> Result<(), String> {
    sys::confine()
}

/// Keeps standard output for the caller alone; anybody else who prints in
/// this process writes to standard error from now on.
pub fn take_stdout() -> std::io::Result<File> {
    sys::take_stdout()
}
