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
    private var rendererHandle = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val mode = intent.getStringExtra(EXTRA_MODE) ?: MODE_NATIVE
        Log.i(TAG, "MainActivity onCreate mode=$mode")

        var view: LynxView? = null
        var hostToken = 0L
        var handle = 0L
        try {
            view = LynxViewBuilder().apply {
                setEnableJSRuntime(false)
                setThreadStrategyForRendering(ThreadStrategyForRendering.ALL_ON_UI)
            }.build(this)
            view.setBackgroundColor(Color.rgb(28, 25, 28))
            setContentView(
                view,
                ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
            hostToken = view.registerNativeRendererHost()
            handle = when (mode) {
                MODE_WASM -> {
                    val bytes = assets.open("calculator.wasm").use { it.readBytes() }
                    LynxBridge.nativeMountWasm(hostToken, bytes)
                }
                else -> LynxBridge.nativeMountCalculator(hostToken)
            }
            check(handle != 0L) { "Failed to mount Lynx renderer (mode=$mode)" }

            lynxView = view
            nativeHostToken = hostToken
            rendererHandle = handle
            Log.i(TAG, "Mounted Lynx renderer mode=$mode handle=$handle")
        } catch (error: Throwable) {
            if (handle != 0L) {
                runCatching { LynxBridge.nativeDestroy(handle) }
            }
            if (hostToken != 0L) {
                runCatching { view?.unregisterNativeRendererHost(hostToken) }
            }
            runCatching { view?.destroy() }
            throw error
        }
    }

    override fun onDestroy() {
        val view = lynxView
        val hostToken = nativeHostToken
        val handle = rendererHandle
        lynxView = null
        nativeHostToken = 0L
        rendererHandle = 0L

        if (handle != 0L) {
            runCatching { LynxBridge.nativeDestroy(handle) }
        }
        if (view != null && hostToken != 0L) {
            runCatching { view.unregisterNativeRendererHost(hostToken) }
        }
        runCatching { view?.destroy() }
        super.onDestroy()
        Log.i(TAG, "MainActivity onDestroy complete")
    }

    override fun onResume() {
        super.onResume()
        lynxView?.onEnterForeground()
    }

    override fun onPause() {
        super.onPause()
        lynxView?.onEnterBackground()
    }

    companion object {
        const val TAG = "LynxHostAndroid"
        const val EXTRA_MODE = "mode"
        const val MODE_NATIVE = "native"
        const val MODE_WASM = "wasm"
    }
}
