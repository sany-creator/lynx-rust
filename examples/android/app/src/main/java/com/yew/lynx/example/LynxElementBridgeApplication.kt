package com.yew.lynx.example

import android.app.Application
import android.util.Log
import com.lynx.tasm.INativeLibraryLoader
import com.lynx.tasm.LynxEnv

class LynxElementBridgeApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        val loader = INativeLibraryLoader { name ->
            try {
                Log.i("LynxHostAndroid", "loadLibrary($name)")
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
        Log.i("LynxHostAndroid", "LynxEnv initialized")
    }
}
