//! Android demo crate wired directly to `lynx_host::HostApp`.
//!
//! Uses the exact same `app.open(WindowConfig, DioxusApp / WasmApp)` API as macOS desktop.

lynx_host::android_main!(|_app| {});

#[cfg(target_os = "android")]
mod demo_triggers {
    use std::ffi::c_void;

    use lynx_dioxus::DioxusApp;
    use lynx_host::WindowConfig;
    use lynx_wasm::WasmApp;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_lynx_rust_example_LauncherActivity_nativeOpenCalculator(
        _env: *mut c_void,
        _class: *mut c_void,
    ) {
        if let Some(app) = lynx_host::android::app() {
            let _ = app.open(
                WindowConfig::default()
                    .with_title("Static Calculator")
                    .with_background_color(0xFF1C_191C),
                DioxusApp::new(lynx_dioxus_calculator::app)
                    .with_options(lynx_dioxus_calculator::mount_options()),
            );
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_lynx_rust_example_LauncherActivity_nativeOpenWindowModalDemo(
        _env: *mut c_void,
        _class: *mut c_void,
    ) {
        if let Some(app) = lynx_host::android::app() {
            let _ = app.open(
                WindowConfig::default()
                    .with_title("Window & Modal Demo")
                    .with_background_color(0xFFF8_FAFC),
                lynx_window_modal_demo::root_app(&app),
            );
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_com_lynx_rust_example_LauncherActivity_nativeOpenExplorer(
        env: *mut c_void,
        _class: *mut c_void,
        default_wasm_path_utf8: *mut c_void,
    ) {
        let home_url = if default_wasm_path_utf8.is_null() {
            None
        } else {
            let bytes =
                unsafe { lynx_host::android::read_jbyte_array(env, default_wasm_path_utf8) };
            String::from_utf8(bytes).ok().filter(|s| !s.is_empty())
        };
        if let Some(app) = lynx_host::android::app() {
            let launch = lynx_explorer::LaunchArgs {
                home_url,
                ..Default::default()
            };
            let _ = app.open(
                WindowConfig::default()
                    .with_title("Lynx Explorer")
                    .with_background_color(0xFF0F_1117),
                lynx_explorer::explorer_app(&app, launch),
            );
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_com_lynx_rust_example_LauncherActivity_nativeOpenWasm(
        env: *mut c_void,
        _class: *mut c_void,
        wasm_bytes: *mut c_void,
    ) {
        let bytes = unsafe { lynx_host::android::read_jbyte_array(env, wasm_bytes) };
        if let Some(app) = lynx_host::android::app() {
            let _ = app.open(
                WindowConfig::default()
                    .with_title("Wasm Calculator")
                    .with_background_color(0xFF1C_191C),
                WasmApp::new(bytes),
            );
        }
    }
}
