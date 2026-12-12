//! Loading shared libraries at run time (mods), straight from the system
//! loader: `LoadLibraryW` on Windows, `dlopen` on Linux.

use std::ffi::{CString, c_void};
use std::path::Path;

/// A loaded library; unloaded when dropped, so nothing obtained from it may
/// be used after that.
pub struct Library(*mut c_void);

#[cfg(windows)]
mod sys {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(lib: *mut c_void, name: *const i8) -> *mut c_void;
        fn FreeLibrary(lib: *mut c_void) -> i32;
    }

    pub fn open(path: &Path) -> Result<*mut c_void, String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a null-terminated UTF-16 path.
        let h = unsafe { LoadLibraryW(wide.as_ptr()) };
        if h.is_null() {
            Err(std::io::Error::last_os_error().to_string())
        } else {
            Ok(h)
        }
    }
    pub fn symbol(h: *mut c_void, name: &CString) -> *mut c_void {
        unsafe { GetProcAddress(h, name.as_ptr() as *const i8) }
    }
    pub fn close(h: *mut c_void) {
        unsafe { FreeLibrary(h) };
    }
}

#[cfg(unix)]
mod sys {
    use super::*;
    use std::ffi::{CStr, c_char, c_int};
    use std::os::unix::ffi::OsStrExt;

    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(lib: *mut c_void) -> c_int;
        fn dlerror() -> *mut c_char;
    }
    const RTLD_NOW: c_int = 2;

    pub fn open(path: &Path) -> Result<*mut c_void, String> {
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: a null-terminated path; dlerror gives a C string or null.
        unsafe {
            let h = dlopen(name.as_ptr(), RTLD_NOW);
            if !h.is_null() {
                return Ok(h);
            }
            let e = dlerror();
            Err(if e.is_null() {
                "unknown error".into()
            } else {
                CStr::from_ptr(e).to_string_lossy().into_owned()
            })
        }
    }
    pub fn symbol(h: *mut c_void, name: &CString) -> *mut c_void {
        unsafe { dlsym(h, name.as_ptr()) }
    }
    pub fn close(h: *mut c_void) {
        unsafe { dlclose(h) };
    }
}

impl Library {
    /// Loads a library. This runs its initialisation code: only open files
    /// the user chose to install.
    pub fn open(path: &Path) -> Result<Library, String> {
        // An absolute path: the system must not go looking elsewhere.
        let path = std::path::absolute(path).map_err(|e| e.to_string())?;
        sys::open(&path).map(Library)
    }

    /// Address of an exported function.
    pub fn symbol(&self, name: &str) -> Option<*mut c_void> {
        let p = sys::symbol(self.0, &CString::new(name).ok()?);
        (!p.is_null()).then_some(p)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        sys::close(self.0);
    }
}
