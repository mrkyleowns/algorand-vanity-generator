//! The few Windows features that Tauri does not cover.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(window: *mut c_void, attribute: u32, value: *const c_void, size: u32) -> i32;
    }

    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const DWMWA_CAPTION_COLOR: u32 = 35;

    pub fn keep_awake(on: bool) {
        // Sound: takes flags only, and applies to the calling thread until it ends
        unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
    }

    pub fn color_title_bar(window: &tauri::WebviewWindow, [r, g, b]: [u8; 3]) {
        let Ok(handle) = window.hwnd() else { return };
        let color = u32::from_le_bytes([r, g, b, 0]);
        // Sound: the handle is valid while `window` is, and `color` outlives the call.
        // Windows 10 does not know this attribute and ignores it.
        unsafe { DwmSetWindowAttribute(handle.0 as _, DWMWA_CAPTION_COLOR, (&raw const color).cast(), 4) };
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn keep_awake(_on: bool) {}
    pub fn color_title_bar(_window: &tauri::WebviewWindow, _rgb: [u8; 3]) {}
}

pub use imp::color_title_bar;

/// Keeps the computer from going to sleep until dropped. The screen may still turn off.
/// Has to be dropped on the thread that made it.
pub struct KeepAwake(std::marker::PhantomData<*const ()>);

impl KeepAwake {
    pub fn new() -> Self {
        imp::keep_awake(true);
        KeepAwake(std::marker::PhantomData)
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        imp::keep_awake(false);
    }
}
