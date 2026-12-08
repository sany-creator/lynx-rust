package com.yew.lynx.example

object LynxBridge {
    init {
        System.loadLibrary("lynx_android_bridge")
    }

    external fun nativeMountCalculator(hostToken: Long): Long
    external fun nativeMountWasm(hostToken: Long, wasmBytes: ByteArray): Long
    external fun nativeDestroy(handle: Long)
}
