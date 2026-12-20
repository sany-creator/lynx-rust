package com.lynx.rust.nativedemo

import android.app.Application
import android.util.Log
import com.lynx.tasm.LynxEnv

class NativeDemoApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        LynxEnv.inst().init(this, null, null, null)
        check(LynxEnv.inst().isInitCompleted) {
            "LynxEnv initialization failed"
        }
        Log.i("LynxNativeDemo", "LynxEnv initialized")
    }
}
