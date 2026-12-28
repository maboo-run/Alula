//! Native additions to the GPUI event loop. Other desktops keep GPUI's
//! standard menus, window decorations, mouse and clipboard handling.
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(target_os = "macos"))]
pub fn arm_pressure() {}
#[cfg(not(target_os = "macos"))]
pub fn take_pressure() -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn pasted_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}
#[cfg(not(target_os = "macos"))]
pub fn move_window(_: &impl raw_window_handle::HasWindowHandle) {}
#[cfg(not(target_os = "macos"))]
pub fn install_window_menu(_: &std::ffi::CStr, _: bool) {}
