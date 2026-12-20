package com.lynx.rust.nativedemo

object NativeDemoHost {
    init {
        System.loadLibrary("lynx_native_demo")
    }

    @JvmStatic
    external fun nativeMount(hostToken: Long): Long

    @JvmStatic
    external fun nativeDestroy(rendererPtr: Long)
}
