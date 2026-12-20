package com.lynx.host

import android.content.Context
import android.graphics.Color
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import com.lynx.react.bridge.ReadableType
import com.lynx.tasm.behavior.Behavior
import com.lynx.tasm.behavior.LynxContext
import com.lynx.tasm.behavior.StylesDiffMap
import com.lynx.tasm.behavior.ui.LynxUI
import com.lynx.tasm.event.LynxDetailEvent

/**
 * Lightweight native Android `<input>` behavior backed by [EditText].
 *
 * Lynx Core's `BuiltInBehavior` on Android does not register `<input>` (which normally lives in
 * `lynx_xelement_input`). Registering this behavior lets `lynx-dioxus` `<input>` elements accept
 * touch focus, show the soft keyboard, display `value`/`placeholder`/`color`/`font-size`, and
 * dispatch `input` events with `detail.value`.
 */
class LynxHostInputBehavior : Behavior("input") {
    override fun createUI(context: LynxContext): LynxUI<*> = LynxHostInputUI(context)
}

private class LynxHostInputUI(context: LynxContext) : LynxUI<EditText>(context) {
    private var suppressTextEvent = false

    override fun createView(context: Context): EditText {
        return EditText(context).apply {
            background = null
            setPadding(0, 0, 0, 0)
            gravity = Gravity.CENTER_VERTICAL
            isSingleLine = true
            isFocusable = true
            isFocusableInTouchMode = true
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
            setTextColor(Color.WHITE)
            setHintTextColor(Color.argb(128, 255, 255, 255))
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)

            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
                override fun afterTextChanged(s: Editable?) {
                    if (suppressTextEvent) return
                    val event = LynxDetailEvent(sign, "input").apply {
                        addDetail("value", s?.toString() ?: "")
                    }
                    lynxContext.eventEmitter.sendCustomEvent(event)
                }
            })
        }
    }

    override fun isFocusable(): Boolean = mView?.isFocusable == true

    override fun onFocusChanged(hasFocus: Boolean, isFocusTransition: Boolean) {
        val view = mView ?: return
        if (isFocusTransition) return
        val imm = view.context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
        if (hasFocus) {
            view.requestFocus()
            imm?.showSoftInput(view, InputMethodManager.SHOW_IMPLICIT)
        } else {
            view.clearFocus()
            imm?.hideSoftInputFromWindow(view.windowToken, 0)
        }
    }

    override fun setFontSize(fontSize: Float) {
        super.setFontSize(fontSize)
        if (fontSize > 0f) {
            mView?.setTextSize(TypedValue.COMPLEX_UNIT_PX, fontSize)
        }
    }

    override fun updatePropertiesInterval(props: StylesDiffMap) {
        super.updatePropertiesInterval(props)
        val view = mView ?: return

        if (props.hasKey("placeholder")) {
            view.hint = props.getString("placeholder") ?: ""
        }
        if (props.hasKey("value")) {
            val next = props.getString("value") ?: ""
            val current = view.text?.toString() ?: ""
            if (current != next) {
                suppressTextEvent = true
                try {
                    view.setText(next)
                    view.setSelection(next.length)
                } finally {
                    suppressTextEvent = false
                }
            }
        }
        if (props.hasKey("color")) {
            val dynamic = props.getDynamic("color")
            val parsedColor = when (dynamic?.type) {
                ReadableType.Int -> dynamic.asInt()
                ReadableType.Long -> dynamic.asLong().toInt()
                ReadableType.String -> runCatching { Color.parseColor(dynamic.asString()) }.getOrNull()
                else -> null
            }
            if (parsedColor != null) {
                view.setTextColor(parsedColor)
                val hintColor = Color.argb(
                    128,
                    Color.red(parsedColor),
                    Color.green(parsedColor),
                    Color.blue(parsedColor),
                )
                view.setHintTextColor(hintColor)
            }
        }
    }
}
