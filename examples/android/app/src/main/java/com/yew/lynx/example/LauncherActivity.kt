package com.yew.lynx.example

import android.app.Activity
import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.Gravity
import android.view.ViewGroup
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

class LauncherActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val directMode = intent.getStringExtra(MainActivity.EXTRA_MODE)
        if (directMode != null) {
            startActivity(
                Intent(this, MainActivity::class.java).putExtra(MainActivity.EXTRA_MODE, directMode)
            )
            finish()
            return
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
                text = "Open Static Calculator (Native)"
                setOnClickListener {
                    startActivity(
                        Intent(this@LauncherActivity, MainActivity::class.java)
                            .putExtra(MainActivity.EXTRA_MODE, MainActivity.MODE_NATIVE)
                    )
                }
            }, buttonLayout(padding))
            addView(Button(this@LauncherActivity).apply {
                text = "Open Dynamic Calculator (WAMR Wasm)"
                setOnClickListener {
                    startActivity(
                        Intent(this@LauncherActivity, MainActivity::class.java)
                            .putExtra(MainActivity.EXTRA_MODE, MainActivity.MODE_WASM)
                    )
                }
            }, buttonLayout(padding / 2))
        })
    }

    private fun buttonLayout(topMargin: Int) = LinearLayout.LayoutParams(
        ViewGroup.LayoutParams.MATCH_PARENT,
        ViewGroup.LayoutParams.WRAP_CONTENT,
    ).apply { this.topMargin = topMargin }
}
