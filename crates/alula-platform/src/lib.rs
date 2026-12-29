//! Platform services. Only the application needs the default desktop feature.
pub mod fs;
pub mod i18n;
pub mod process;
pub use fs::is_executable;

#[cfg(feature = "desktop")]
pub mod desktop;
#[cfg(feature = "desktop")]
pub mod preview;
#[cfg(feature = "desktop")]
pub mod ssh;

#[cfg(feature = "desktop")]
mod settings;
#[cfg(feature = "desktop")]
mod system;
#[cfg(feature = "desktop")]
mod terminal;

#[cfg(feature = "desktop")]
pub use settings::{
    Bookmark, ColorSchemes, LineAnchor, MarkdownTheme, SavedProject, SavedTab, SavedView, Settings,
    SettingsStore, Theme, WindowPreferences,
};
#[cfg(feature = "desktop")]
pub use system::{detect_git, detect_shell, open_default, open_in_editor, reveal_in_file_manager};
#[cfg(feature = "desktop")]
pub use terminal::{TerminalCell, TerminalColor, TerminalSession, TerminalSnapshot};

#[cfg(windows)]
mod windows_job;

#[cfg(feature = "desktop")]
/// Consult system preferences on the UI thread, including changes while running.
pub fn prefers_reduced_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Return unused allocator pages after a burst of work. Call off the UI thread.
pub fn release_unused_memory() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut libc::malloc_zone_t, goal: usize) -> usize;
        }
        // SAFETY: malloc/malloc.h defines NULL as all zones and zero as
        // best-effort release. No pointers to live allocations are passed.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
}
