package com.lynx.host

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.util.Log
import java.util.concurrent.ConcurrentHashMap

/**
 * Reusable Android host runtime bridging `lynx-host`'s `HostApp::open` / `WindowHandle::close`
 * to Android `LynxHostActivity` instances.
 */
object LynxHostRuntime {
    private const val TAG = "LynxHost"
    private lateinit var appContext: Application
    private val activities = ConcurrentHashMap<Long, Activity>()

    fun init(application: Application, nativeLibraryName: String) {
        appContext = application
        System.loadLibrary(nativeLibraryName)
        nativeInit(this)
    }

    @Suppress("unused") // Called from Rust `AndroidRuntimeBridge::open` via JNI
    fun openWindow(windowId: Long, title: String, hasBgColor: Boolean, bgColor: Int) {
        val intent = Intent(appContext, LynxHostActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            putExtra(LynxHostActivity.EXTRA_WINDOW_ID, windowId)
            putExtra(LynxHostActivity.EXTRA_TITLE, title)
            putExtra(LynxHostActivity.EXTRA_HAS_BG, hasBgColor)
            putExtra(LynxHostActivity.EXTRA_BG_COLOR, bgColor)
        }
        appContext.startActivity(intent)
    }

    @Suppress("unused") // Called from Rust `AndroidRuntimeBridge::close` via JNI
    fun closeWindow(windowId: Long) {
        activities[windowId]?.let { activity ->
            activity.runOnUiThread { activity.finish() }
        }
    }

    internal fun attachWindow(windowId: Long, activity: Activity, hostToken: Long): Boolean {
        activities[windowId] = activity
        val ok = nativeAttachWindow(windowId, hostToken)
        if (!ok) {
            activities.remove(windowId)
            Log.e(TAG, "nativeAttachWindow failed for windowId=$windowId")
        }
        return ok
    }

    internal fun detachWindow(windowId: Long) {
        activities.remove(windowId)
        nativeDetachWindow(windowId)
    }

    private external fun nativeInit(runtime: LynxHostRuntime)
    private external fun nativeAttachWindow(windowId: Long, hostToken: Long): Boolean
    private external fun nativeDetachWindow(windowId: Long)
}
