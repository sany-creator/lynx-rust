package com.lynx.host

import android.app.Activity
import android.app.Application
import android.app.Dialog
import android.content.Intent
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.ViewGroup
import android.view.Window
import android.view.WindowManager
import android.widget.FrameLayout
import com.lynx.tasm.LynxEnv
import com.lynx.tasm.LynxView
import com.lynx.tasm.LynxViewBuilder
import com.lynx.tasm.ThreadStrategyForRendering
import java.lang.ref.WeakReference
import java.util.concurrent.ConcurrentHashMap

/**
 * Reusable Android host runtime bridging `lynx-host` (`HostApp::open` / `WindowHandle::close`)
 * to Android `LynxHostActivity` (Window) and Android system `Dialog` (Dialog / Sheet).
 */
object LynxHostRuntime {
    private const val TAG = "LynxHost"
    private const val PRESENTATION_WINDOW = 0
    private const val PRESENTATION_DIALOG = 1
    private const val PRESENTATION_SHEET = 2

    private lateinit var appContext: Application
    private val mainHandler = Handler(Looper.getMainLooper())
    private val activities = ConcurrentHashMap<Long, Activity>()
    private val dialogs = ConcurrentHashMap<Long, Dialog>()
    @Volatile
    private var topActivityRef: WeakReference<Activity>? = null

    fun init(application: Application, nativeLibraryName: String) {
        appContext = application
        LynxEnv.inst().addBehavior(LynxHostInputBehavior())
        application.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityResumed(activity: Activity) {
                topActivityRef = WeakReference(activity)
            }
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {
                topActivityRef = WeakReference(activity)
            }
            override fun onActivityStarted(activity: Activity) {
                topActivityRef = WeakReference(activity)
            }
            override fun onActivityStopped(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
            override fun onActivityDestroyed(activity: Activity) {
                if (topActivityRef?.get() === activity) {
                    topActivityRef = null
                }
            }
        })
        System.loadLibrary(nativeLibraryName)
        nativeInit(this)
    }

    @Suppress("unused") // Called from Rust `AndroidRuntimeBridge::open` via JNI
    fun openWindow(
        windowId: Long,
        title: String,
        presentation: Int,
        hasBgColor: Boolean,
        bgColor: Int,
    ) {
        when (presentation) {
            PRESENTATION_DIALOG, PRESENTATION_SHEET -> {
                mainHandler.post {
                    openSystemDialog(windowId, title, presentation == PRESENTATION_SHEET, hasBgColor, bgColor)
                }
            }
            else -> {
                val intent = Intent(appContext, LynxHostActivity::class.java).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    putExtra(LynxHostActivity.EXTRA_WINDOW_ID, windowId)
                    putExtra(LynxHostActivity.EXTRA_TITLE, title)
                    putExtra(LynxHostActivity.EXTRA_HAS_BG, hasBgColor)
                    putExtra(LynxHostActivity.EXTRA_BG_COLOR, bgColor)
                }
                appContext.startActivity(intent)
            }
        }
    }

    private fun openSystemDialog(
        windowId: Long,
        title: String,
        isSheet: Boolean,
        hasBgColor: Boolean,
        bgColor: Int,
    ) {
        val activity = topActivityRef?.get()?.takeIf { !it.isFinishing && !it.isDestroyed }
        if (activity == null) {
            Log.e(TAG, "No active Activity to host system Dialog/Sheet (windowId=$windowId)")
            nativeDetachWindow(windowId)
            return
        }

        val dialog = Dialog(activity)
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE)
        dialog.setCancelable(true)
        dialog.setCanceledOnTouchOutside(true)

        val lynxView = LynxViewBuilder().apply {
            setEnableJSRuntime(false)
            setThreadStrategyForRendering(ThreadStrategyForRendering.ALL_ON_UI)
        }.build(activity)
        if (hasBgColor) {
            lynxView.setBackgroundColor(bgColor)
        }

        val density = activity.resources.displayMetrics.density
        val radius = 18f * density
        val container = FrameLayout(activity).apply {
            background = GradientDrawable().apply {
                setColor(if (hasBgColor) bgColor else Color.WHITE)
                cornerRadii = if (isSheet) {
                    floatArrayOf(radius, radius, radius, radius, 0f, 0f, 0f, 0f)
                } else {
                    floatArrayOf(radius, radius, radius, radius, radius, radius, radius, radius)
                }
            }
            clipToOutline = true
            addView(
                lynxView,
                FrameLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.MATCH_PARENT,
                ),
            )
        }

        dialog.setContentView(container)

        val metrics = activity.resources.displayMetrics
        dialog.window?.apply {
            setBackgroundDrawable(ColorDrawable(Color.TRANSPARENT))
            addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND)
            setDimAmount(0.5f)
            val params = attributes
            if (isSheet) {
                params.gravity = Gravity.BOTTOM
                params.width = WindowManager.LayoutParams.MATCH_PARENT
                params.height = (metrics.heightPixels * 0.48f).toInt()
            } else {
                params.gravity = Gravity.CENTER
                params.width = (metrics.widthPixels * 0.88f).toInt()
                params.height = (metrics.heightPixels * 0.36f).toInt()
            }
            attributes = params
        }

        val hostToken = lynxView.registerNativeRendererHost()
        if (!nativeAttachWindow(windowId, hostToken)) {
            Log.e(TAG, "nativeAttachWindow failed for system Dialog/Sheet windowId=$windowId")
            runCatching { lynxView.unregisterNativeRendererHost(hostToken) }
            runCatching { lynxView.destroy() }
            return
        }

        dialogs[windowId] = dialog
        dialog.setOnDismissListener {
            dialogs.remove(windowId)
            runCatching { nativeDetachWindow(windowId) }
            runCatching { lynxView.unregisterNativeRendererHost(hostToken) }
            runCatching { lynxView.destroy() }
        }
        dialog.show()
        Log.i(TAG, "Presented Android system ${if (isSheet) "Sheet" else "Dialog"} windowId=$windowId title=$title")
    }

    @Suppress("unused") // Called from Rust `AndroidRuntimeBridge::close` via JNI
    fun closeWindow(windowId: Long) {
        dialogs.remove(windowId)?.let { dialog ->
            mainHandler.post { if (dialog.isShowing) dialog.dismiss() }
            return
        }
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
