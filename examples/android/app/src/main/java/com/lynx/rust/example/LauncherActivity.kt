package com.lynx.rust.example

import android.app.Activity
import android.graphics.Color
import android.os.Bundle
import android.view.Gravity
import android.view.ViewGroup
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import java.io.File

class LauncherActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        when (intent.getStringExtra(EXTRA_MODE)) {
            MODE_EXPLORER -> {
                openExplorer()
                finish()
                return
            }
            MODE_NATIVE -> {
                nativeOpenCalculator()
                finish()
                return
            }
            MODE_WASM -> {
                val bytes = assets.open("calculator.wasm").use { it.readBytes() }
                nativeOpenWasm(bytes)
                finish()
                return
            }
            MODE_DEMO -> {
                nativeOpenWindowModalDemo()
                finish()
                return
            }
        }

        val padding = (24 * resources.displayMetrics.density).toInt()
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setPadding(padding, padding, padding, padding)
            setBackgroundColor(Color.rgb(245, 242, 234))
            addView(TextView(this@LauncherActivity).apply {
                text = "Dioxus × Lynx (Android)"
                textSize = 26f
                gravity = Gravity.CENTER
                setTextColor(Color.rgb(35, 42, 38))
            })
            addView(Button(this@LauncherActivity).apply {
                text = "Open Lynx Explorer"
                setOnClickListener { openExplorer() }
            }, buttonLayout(padding))
            addView(Button(this@LauncherActivity).apply {
                text = "Open Static Calculator (Native)"
                setOnClickListener { nativeOpenCalculator() }
            }, buttonLayout(padding / 2))
            addView(Button(this@LauncherActivity).apply {
                text = "Open Dynamic Calculator (WAMR Wasm)"
                setOnClickListener {
                    val bytes = assets.open("calculator.wasm").use { it.readBytes() }
                    nativeOpenWasm(bytes)
                }
            }, buttonLayout(padding / 2))
            addView(Button(this@LauncherActivity).apply {
                text = "Open <Window> + <Modal> Demo"
                setOnClickListener { nativeOpenWindowModalDemo() }
            }, buttonLayout(padding / 2))
        })
    }

    private fun openExplorer() {
        val stagedWasm = stageBundledCalculatorWasm()
        nativeOpenExplorer(stagedWasm.absolutePath.toByteArray(Charsets.UTF_8))
    }

    private fun stageBundledCalculatorWasm(): File {
        val target = File(cacheDir, "lynx_dioxus_calculator.wasm")
        assets.open("calculator.wasm").use { input ->
            target.outputStream().use { output -> input.copyTo(output) }
        }
        return target
    }

    private fun buttonLayout(topMargin: Int) = LinearLayout.LayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.WRAP_CONTENT,
    ).apply { this.topMargin = topMargin }

    companion object {
        const val EXTRA_MODE = "mode"
        const val MODE_EXPLORER = "explorer"
        const val MODE_NATIVE = "native"
        const val MODE_WASM = "wasm"
        const val MODE_DEMO = "demo"

        @JvmStatic
        private external fun nativeOpenExplorer(defaultWasmPathUtf8: ByteArray)

        @JvmStatic
        private external fun nativeOpenCalculator()

        @JvmStatic
        private external fun nativeOpenWasm(wasmBytes: ByteArray)

        @JvmStatic
        private external fun nativeOpenWindowModalDemo()
    }
}
