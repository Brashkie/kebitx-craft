//! Memory for machine code made at run time (compiled add-ons). Never
//! writable and executable at once: it is filled first, then sealed.

use std::ffi::c_void;

/// Sealed machine code; freed when dropped, so nothing in it may run after.
pub struct Code {
    ptr: *mut c_void,
    len: usize,
}

#[cfg(windows)]
mod sys {
    use super::*;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualProtect(addr: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
        fn VirtualFree(addr: *mut c_void, size: usize, kind: u32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn FlushInstructionCache(process: *mut c_void, addr: *const c_void, size: usize) -> i32;
    }
    const COMMIT_RESERVE: u32 = 0x3000;
    const RELEASE: u32 = 0x8000;
    const READ_WRITE: u32 = 0x04;
    const EXECUTE_READ: u32 = 0x20;

    pub unsafe fn alloc(len: usize) -> *mut c_void {
        unsafe { VirtualAlloc(std::ptr::null_mut(), len, COMMIT_RESERVE, READ_WRITE) }
    }
    pub unsafe fn seal(p: *mut c_void, len: usize) -> bool {
        let mut old = 0;
        unsafe {
            VirtualProtect(p, len, EXECUTE_READ, &mut old) != 0
                && FlushInstructionCache(GetCurrentProcess(), p, len) != 0
        }
    }
    pub unsafe fn free(p: *mut c_void, _len: usize) {
        unsafe { VirtualFree(p, 0, RELEASE) };
    }
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::ffi::c_int;
    unsafe extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            offset: i64,
        ) -> *mut c_void;
        fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }
    const READ: c_int = 1;
    const WRITE: c_int = 2;
    const EXEC: c_int = 4;
    const PRIVATE_ANONYMOUS: c_int = 0x22;

    pub unsafe fn alloc(len: usize) -> *mut c_void {
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                READ | WRITE,
                PRIVATE_ANONYMOUS,
                -1,
                0,
            )
        };
        if p as isize == -1 {
            std::ptr::null_mut()
        } else {
            p
        }
    }
    pub unsafe fn seal(p: *mut c_void, len: usize) -> bool {
        unsafe { mprotect(p, len, READ | EXEC) == 0 }
    }
    pub unsafe fn free(p: *mut c_void, len: usize) {
        unsafe { munmap(p, len) };
    }
}

impl Code {
    /// Copies `bytes` (not empty) into executable memory.
    pub fn new(bytes: &[u8]) -> Result<Code, String> {
        if bytes.is_empty() {
            return Err("no code".into());
        }
        // SAFETY: a fresh mapping of `len` bytes, written before it is sealed.
        unsafe {
            let ptr = sys::alloc(bytes.len());
            if ptr.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let code = Code {
                ptr,
                len: bytes.len(),
            };
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
            if !sys::seal(ptr, bytes.len()) {
                return Err(std::io::Error::last_os_error().to_string());
            }
            Ok(code)
        }
    }

    /// Address of the byte at `offset`.
    pub fn at(&self, offset: usize) -> *const c_void {
        assert!(offset < self.len);
        // SAFETY: inside the mapping.
        unsafe { (self.ptr as *const u8).add(offset) as *const c_void }
    }
}

impl Drop for Code {
    fn drop(&mut self) {
        // SAFETY: ours, and nothing in it runs any more.
        unsafe { sys::free(self.ptr, self.len) };
    }
}
