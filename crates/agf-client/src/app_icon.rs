//! Native application & macOS Dock icon support (zero extra Cargo dependencies).

const ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/rge-app-icon.png");

/// Decode the embedded 512x512 RGBA app icon for winit windows (Windows/Linux taskbar & titlebar).
pub fn window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(ICON_PNG).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

/// Set the macOS Dock icon at runtime via AppKit (`NSApplication.sharedApplication.setApplicationIconImage:`)
/// so launching a bare CLI binary (`agf-client`) displays the custom RGE emblem instead of the Unix `exec` icon.
pub fn install_dock_icon() {
    #[cfg(target_os = "macos")]
    unsafe {
        use std::ffi::{CStr, c_char, c_void};

        #[link(name = "objc")]
        unsafe extern "C" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
        }

        type Msg0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type Msg1Ptr = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void;
        type Msg1Void = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
        type MsgData =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *const u8, usize) -> *mut c_void;

        let msg0: Msg0 = std::mem::transmute(objc_msgSend as *const ());
        let msg1_ptr: Msg1Ptr = std::mem::transmute(objc_msgSend as *const ());
        let msg1_void: Msg1Void = std::mem::transmute(objc_msgSend as *const ());
        let msg_data: MsgData = std::mem::transmute(objc_msgSend as *const ());

        let ns_app_cls = objc_getClass(CStr::from_bytes_with_nul(b"NSApplication\0").unwrap().as_ptr());
        let ns_data_cls = objc_getClass(CStr::from_bytes_with_nul(b"NSData\0").unwrap().as_ptr());
        let ns_image_cls = objc_getClass(CStr::from_bytes_with_nul(b"NSImage\0").unwrap().as_ptr());
        if ns_app_cls.is_null() || ns_data_cls.is_null() || ns_image_cls.is_null() {
            return;
        }

        let sel_shared = sel_registerName(CStr::from_bytes_with_nul(b"sharedApplication\0").unwrap().as_ptr());
        let sel_data_bytes = sel_registerName(CStr::from_bytes_with_nul(b"dataWithBytes:length:\0").unwrap().as_ptr());
        let sel_alloc = sel_registerName(CStr::from_bytes_with_nul(b"alloc\0").unwrap().as_ptr());
        let sel_init_data = sel_registerName(CStr::from_bytes_with_nul(b"initWithData:\0").unwrap().as_ptr());
        let sel_set_icon = sel_registerName(CStr::from_bytes_with_nul(b"setApplicationIconImage:\0").unwrap().as_ptr());
        let sel_release = sel_registerName(CStr::from_bytes_with_nul(b"release\0").unwrap().as_ptr());

        let app = msg0(ns_app_cls, sel_shared);
        if app.is_null() {
            return;
        }
        let data = msg_data(ns_data_cls, sel_data_bytes, ICON_PNG.as_ptr(), ICON_PNG.len());
        if data.is_null() {
            return;
        }
        let img_alloc = msg0(ns_image_cls, sel_alloc);
        let img = msg1_ptr(img_alloc, sel_init_data, data);
        if !img.is_null() {
            msg1_void(app, sel_set_icon, img);
            let _ = msg0(img, sel_release);
        }
    }
}
