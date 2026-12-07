package com.yew.lynx.example

import android.app.Activity
import android.graphics.Color
import android.os.Bundle
import android.util.Log
import android.view.ViewGroup
import com.lynx.tasm.LynxView
import com.lynx.tasm.LynxViewBuilder
import com.lynx.tasm.ThreadStrategyForRendering

class MainActivity : Activity() {
    private var lynxView: LynxView? = null
    private var nativeHostToken = 0L
    private var nativeSessionPtr = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Log.i(TAG, "MainActivity onCreate")
        val view = LynxViewBuilder().apply {
            setEnableJSRuntime(false)
            setThreadStrategyForRendering(ThreadStrategyForRendering.ALL_ON_UI)
        }.build(this)
        view.setBackgroundColor(Color.rgb(245, 242, 234))

        val hostToken = view.registerNativeRendererHost()
        check(hostToken != 0L) { "registerNativeRendererHost returned 0" }

        setContentView(
            view,
            ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            ),
        )

        val sessionPtr = NativeDemoHost.nativeMount(hostToken)
        check(sessionPtr != 0L) { "NativeDemoHost.nativeMount failed" }

        lynxView = view
        nativeHostToken = hostToken
        nativeSessionPtr = sessionPtr
        Log.i(TAG, "Mounted zero-DSL pure-Rust demo (host=$hostToken, session=$sessionPtr)")
    }

    override fun onDestroy() {
        val sessionPtr = nativeSessionPtr
        val hostToken = nativeHostToken
        val view = lynxView
        nativeSessionPtr = 0L
        nativeHostToken = 0L
        lynxView = null

        if (sessionPtr != 0L) {
            runCatching { NativeDemoHost.nativeDestroy(sessionPtr) }
        }
        if (view != null && hostToken != 0L) {
            runCatching { view.unregisterNativeRendererHost(hostToken) }
        }
        runCatching { view?.destroy() }
        super.onDestroy()
    }

    override fun onResume() {
        super.onResume()
        lynxView?.onEnterForeground()
    }

    override fun onPause() {
        lynxView?.onEnterBackground()
        super.onPause()
    }

    companion object {
        const val TAG = "LynxNativeDemo"
    }
}
