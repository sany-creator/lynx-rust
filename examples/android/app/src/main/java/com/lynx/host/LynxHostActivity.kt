package com.lynx.host

import android.app.Activity
import android.os.Bundle
import android.util.Log
import android.view.ViewGroup
import com.lynx.tasm.LynxView
import com.lynx.tasm.LynxViewBuilder
import com.lynx.tasm.ThreadStrategyForRendering

/**
 * Generic Android `Activity` backing a single `lynx-host` window (`HostApp::open`).
 */
class LynxHostActivity : Activity() {
    private var lynxView: LynxView? = null
    private var hostToken = 0L
    private var windowId = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        windowId = intent.getLongExtra(EXTRA_WINDOW_ID, 0L)
        val titleText = intent.getStringExtra(EXTRA_TITLE)
        if (!titleText.isNullOrEmpty()) {
            title = titleText
        }
        val hasBg = intent.getBooleanExtra(EXTRA_HAS_BG, false)
        val bgColor = intent.getIntExtra(EXTRA_BG_COLOR, 0)

        var view: LynxView? = null
        var token = 0L
        try {
            view = LynxViewBuilder().apply {
                setEnableJSRuntime(false)
                setThreadStrategyForRendering(ThreadStrategyForRendering.ALL_ON_UI)
            }.build(this)
            if (hasBg) {
                view.setBackgroundColor(bgColor)
            }
            setContentView(
                view,
                ViewGroup.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
            token = view.registerNativeRendererHost()
            check(LynxHostRuntime.attachWindow(windowId, this, token)) {
                "Failed to attach LynxHostActivity (windowId=$windowId)"
            }
            lynxView = view
            hostToken = token
            Log.i(TAG, "Attached LynxHostActivity windowId=$windowId title=$titleText")
        } catch (error: Throwable) {
            if (token != 0L) {
                runCatching { view?.unregisterNativeRendererHost(token) }
            }
            runCatching { view?.destroy() }
            throw error
        }
    }

    override fun onDestroy() {
        val view = lynxView
        val token = hostToken
        val id = windowId
        lynxView = null
        hostToken = 0L
        windowId = 0L

        if (id != 0L) {
            runCatching { LynxHostRuntime.detachWindow(id) }
        }
        if (view != null && token != 0L) {
            runCatching { view.unregisterNativeRendererHost(token) }
        }
        runCatching { view?.destroy() }
        super.onDestroy()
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
        private const val TAG = "LynxHost"
        const val EXTRA_WINDOW_ID = "com.lynx.host.WINDOW_ID"
        const val EXTRA_TITLE = "com.lynx.host.TITLE"
        const val EXTRA_HAS_BG = "com.lynx.host.HAS_BG"
        const val EXTRA_BG_COLOR = "com.lynx.host.BG_COLOR"
    }
}
