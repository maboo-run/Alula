//! AppKit entry points are only valid on the main thread. Keep their raw
//! handles and temporary pointers on this side of the application boundary.
mod pdf;
use objc2::MainThreadMarker;
pub use pdf::{PdfStyle, write_pdf};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ffi::{CStr, OsStr, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::PathBuf,
};

unsafe extern "C" {
    fn alula_install_window_menu(title: *const c_char, bind_minimize: bool);
    fn alula_drag_from_space(view: *mut c_void);
    fn alula_begin_pressure();
    fn alula_take_pressure() -> bool;
    fn alula_pasted_files(context: *mut c_void, visit: extern "C" fn(*mut c_void, *const c_char));
}

fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("AppKit requires the main thread")
}

pub fn install_window_menu(title: &CStr, bind_minimize: bool) {
    main_thread();
    // SAFETY: AppKit copies the UTF-8 title before returning.
    unsafe { alula_install_window_menu(title.as_ptr(), bind_minimize) };
}

pub fn move_window(window: &impl HasWindowHandle) {
    main_thread();
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::AppKit(appkit) = handle.as_raw()
    {
        // SAFETY: the borrowed NSView is valid during this mouse callback.
        unsafe { alula_drag_from_space(appkit.ns_view.as_ptr()) }
    }
}

pub fn arm_pressure() {
    main_thread();
    // SAFETY: the pressure latch is confined to AppKit's event thread.
    unsafe { alula_begin_pressure() }
}

pub fn take_pressure() -> bool {
    main_thread();
    // SAFETY: consume the same main-thread latch once per press.
    unsafe { alula_take_pressure() }
}

pub fn pasted_files() -> Vec<PathBuf> {
    extern "C" fn collect(context: *mut c_void, path: *const c_char) {
        // SAFETY: the native iterator calls us synchronously with a
        // non-null fileSystemRepresentation and the original context.
        unsafe {
            let files = &mut *context.cast::<Vec<PathBuf>>();
            files.push(PathBuf::from(OsStr::from_bytes(
                CStr::from_ptr(path).to_bytes(),
            )));
        }
    }
    main_thread();
    let mut files = Vec::new();
    // SAFETY: the iterator never retains the callback or its context.
    unsafe { alula_pasted_files(std::ptr::from_mut(&mut files).cast(), collect) }
    files
}
