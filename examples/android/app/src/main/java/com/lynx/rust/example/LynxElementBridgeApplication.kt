package com.lynx.rust.example

import android.app.Application
import android.util.Log
import com.lynx.host.LynxHostRuntime
import com.lynx.tasm.INativeLibraryLoader
import com.lynx.tasm.LynxEnv

class LynxElementBridgeApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        val loader = INativeLibraryLoader { name ->
            try {
                System.loadLibrary(name)
            } catch (err: UnsatisfiedLinkError) {
                Log.e("LynxHostAndroid", "loadLibrary($name) failed: ${err.message}", err)
                throw err
            }
        }
        LynxEnv.inst().init(this, loader, null, null)
        check(LynxEnv.inst().isInitCompleted) {
            "LynxEnv initialization failed; verify the pinned arm64 native libraries"
        }
        LynxHostRuntime.init(this, "lynx_android_bridge")
        Log.i("LynxHostAndroid", "LynxEnv + LynxHostRuntime initialized")
    }
}
