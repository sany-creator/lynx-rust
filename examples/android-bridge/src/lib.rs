//! Pure-Rust Android JNI bridge hosting both static Dioxus pages (`lynx_dioxus::mount`)
//! and dynamic Wasm pages (`lynx_wasm_host::mount`) on top of `lynx_host::android`.

#[cfg(target_os = "android")]
mod jni_exports {
    use std::ffi::c_void;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_yew_lynx_example_LynxBridge_nativeMountCalculator(
        _env: *mut c_void,
        _class: *mut c_void,
        host_token: i64,
    ) -> i64 {
        lynx_host::android::mount_raw(host_token, |api, host| {
            lynx_dioxus::mount_with_options(
                api,
                host,
                lynx_dioxus_calculator::app,
                lynx_dioxus_calculator::mount_options(),
            )
        })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_com_yew_lynx_example_LynxBridge_nativeMountWasm(
        env: *mut c_void,
        _class: *mut c_void,
        host_token: i64,
        wasm_bytes: *mut c_void,
    ) -> i64 {
        let bytes = unsafe { lynx_host::android::read_jbyte_array(env, wasm_bytes) };
        lynx_host::android::mount_raw(host_token, |api, host| {
            lynx_wasm_host::mount(api, host, bytes)
        })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "system" fn Java_com_yew_lynx_example_LynxBridge_nativeDestroy(
        _env: *mut c_void,
        _class: *mut c_void,
        handle: i64,
    ) {
        unsafe { lynx_host::android::destroy_raw(handle) };
    }
}
