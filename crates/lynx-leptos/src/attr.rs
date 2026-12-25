//! Leptos 0.8-compatible attribute, class, and style traits for [`crate::html::Element`].
//!
//! Matches official Leptos 0.8 (`tachys 0.2`) builder signatures:
//! - `.style(("color", "red"))`, `.style(("color", move || ...))`, `.style("padding: 12px;")`
//! - `.class("btn")`, `.class(("active", move || cond.get()))`, `.class(move || ...)`
//! - `.attr("aria-label", "Add")`, `.disabled(move || count.get() == 0)`

use std::borrow::Cow;

use lynx_dom::NodeKey;
use reactive_graph::computed::{ArcMemo, Memo};
use reactive_graph::effect::RenderEffect;
use reactive_graph::owner::Owner;
use reactive_graph::signal::{ArcReadSignal, ArcRwSignal, ReadSignal, RwSignal};
use reactive_graph::traits::Get;

use crate::runtime::{AttrValue, Runtime};

fn attach_effect_cleanup<T: Send + Sync + 'static>(effect: RenderEffect<T>) {
    Owner::on_cleanup(move || drop(effect));
}

// ---------------------------------------------------------------------------
// IntoAttrValue
// ---------------------------------------------------------------------------

/// Static value convertible to an optional Lynx attribute value (`None` removes the attribute).
pub trait IntoStaticAttrValue: 'static {
    fn into_attr_value(self) -> Option<AttrValue>;
}

impl IntoStaticAttrValue for &'static str {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Str(self.to_owned()))
    }
}

impl IntoStaticAttrValue for String {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Str(self))
    }
}

impl IntoStaticAttrValue for Cow<'static, str> {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Str(self.into_owned()))
    }
}

impl IntoStaticAttrValue for bool {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Bool(self))
    }
}

impl IntoStaticAttrValue for i32 {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Int(i64::from(self)))
    }
}

impl IntoStaticAttrValue for i64 {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Int(self))
    }
}

impl IntoStaticAttrValue for u32 {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Int(i64::from(self)))
    }
}

impl IntoStaticAttrValue for usize {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Int(self as i64))
    }
}

impl IntoStaticAttrValue for f32 {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Float(f64::from(self)))
    }
}

impl IntoStaticAttrValue for f64 {
    fn into_attr_value(self) -> Option<AttrValue> {
        Some(AttrValue::Float(self))
    }
}

impl<T: IntoStaticAttrValue> IntoStaticAttrValue for Option<T> {
    fn into_attr_value(self) -> Option<AttrValue> {
        self.and_then(IntoStaticAttrValue::into_attr_value)
    }
}

/// Static or reactive attribute value accepted by `.attr(name, value)`, `.id(value)`, `.disabled(value)`, etc.
pub trait IntoAttrValue: 'static {
    fn apply(self, rt: &Runtime, key: NodeKey, name: String);
}

macro_rules! impl_static_into_attr {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoAttrValue for $ty {
                fn apply(self, rt: &Runtime, key: NodeKey, name: String) {
                    rt.set_attr(key, name, self.into_attr_value());
                }
            }
        )*
    };
}

impl_static_into_attr!(
    &'static str,
    String,
    Cow<'static, str>,
    bool,
    i32,
    i64,
    u32,
    usize,
    f32,
    f64,
);

impl<T: IntoStaticAttrValue> IntoAttrValue for Option<T> {
    fn apply(self, rt: &Runtime, key: NodeKey, name: String) {
        rt.set_attr(key, name, self.into_attr_value());
    }
}

impl<F, V> IntoAttrValue for F
where
    F: FnMut() -> V + 'static,
    V: IntoStaticAttrValue,
{
    fn apply(mut self, rt: &Runtime, key: NodeKey, name: String) {
        let rt = rt.clone();
        let effect = RenderEffect::new(move |prev: Option<Option<AttrValue>>| {
            let next = self().into_attr_value();
            if prev.as_ref() != Some(&next) {
                rt.set_attr(key, name.clone(), next.clone());
            }
            next
        });
        attach_effect_cleanup(effect);
    }
}

macro_rules! impl_signal_into_attr {
    ($($sig:ident),* $(,)?) => {
        $(
            impl<T> IntoAttrValue for $sig<T>
            where
                T: IntoStaticAttrValue + Clone + Send + Sync + 'static,
            {
                fn apply(self, rt: &Runtime, key: NodeKey, name: String) {
                    (move || self.get()).apply(rt, key, name);
                }
            }
        )*
    };
}

impl_signal_into_attr!(
    ReadSignal,
    RwSignal,
    Memo,
    ArcReadSignal,
    ArcRwSignal,
    ArcMemo,
);

// ---------------------------------------------------------------------------
// IntoClass
// ---------------------------------------------------------------------------

/// Static value representing a base `class="..."` string.
pub trait IntoClassBase: 'static {
    fn into_class_base(self) -> Option<String>;
}

impl IntoClassBase for &'static str {
    fn into_class_base(self) -> Option<String> {
        Some(self.to_owned())
    }
}

impl IntoClassBase for String {
    fn into_class_base(self) -> Option<String> {
        Some(self)
    }
}

impl IntoClassBase for Cow<'static, str> {
    fn into_class_base(self) -> Option<String> {
        Some(self.into_owned())
    }
}

impl<T: IntoClassBase> IntoClassBase for Option<T> {
    fn into_class_base(self) -> Option<String> {
        self.and_then(IntoClassBase::into_class_base)
    }
}

/// Static or reactive boolean toggle for `.class(("active", cond))`.
pub trait IntoBoolToggle: 'static {
    fn apply_toggle(self, rt: &Runtime, key: NodeKey, class_name: String);
}

impl IntoBoolToggle for bool {
    fn apply_toggle(self, rt: &Runtime, key: NodeKey, class_name: String) {
        rt.set_class_toggle(key, &class_name, self);
    }
}

impl<F> IntoBoolToggle for F
where
    F: FnMut() -> bool + 'static,
{
    fn apply_toggle(mut self, rt: &Runtime, key: NodeKey, class_name: String) {
        let rt = rt.clone();
        let effect = RenderEffect::new(move |prev: Option<bool>| {
            let next = self();
            if prev != Some(next) {
                rt.set_class_toggle(key, &class_name, next);
            }
            next
        });
        attach_effect_cleanup(effect);
    }
}

macro_rules! impl_signal_bool_toggle {
    ($($sig:ident),* $(,)?) => {
        $(
            impl IntoBoolToggle for $sig<bool> {
                fn apply_toggle(self, rt: &Runtime, key: NodeKey, class_name: String) {
                    (move || self.get()).apply_toggle(rt, key, class_name);
                }
            }
        )*
    };
}

impl_signal_bool_toggle!(
    ReadSignal,
    RwSignal,
    Memo,
    ArcReadSignal,
    ArcRwSignal,
    ArcMemo,
);

/// Class argument accepted by [`crate::html::Element::class`], matching Leptos 0.8 `IntoClass`:
/// - `.class("btn primary")` (static base class string)
/// - `.class(move || if pos { "card positive" } else { "card" })` (reactive base class string)
/// - `.class(("active", move || is_active.get()))` (reactive class toggle)
pub trait IntoClass: 'static {
    fn apply(self, rt: &Runtime, key: NodeKey);
}

impl IntoClass for &'static str {
    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_class_base(key, Some(self.to_owned()));
    }
}

impl IntoClass for String {
    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_class_base(key, Some(self));
    }
}

impl IntoClass for Cow<'static, str> {
    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_class_base(key, Some(self.into_owned()));
    }
}

impl<T: IntoClassBase> IntoClass for Option<T> {
    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_class_base(key, self.into_class_base());
    }
}

impl<K, B> IntoClass for (K, B)
where
    K: Into<String> + 'static,
    B: IntoBoolToggle,
{
    fn apply(self, rt: &Runtime, key: NodeKey) {
        self.1.apply_toggle(rt, key, self.0.into());
    }
}

impl<F, C> IntoClass for F
where
    F: FnMut() -> C + 'static,
    C: IntoClassBase,
{
    fn apply(mut self, rt: &Runtime, key: NodeKey) {
        let rt = rt.clone();
        let effect = RenderEffect::new(move |prev: Option<Option<String>>| {
            let next = self().into_class_base();
            if prev.as_ref() != Some(&next) {
                rt.set_class_base(key, next.clone());
            }
            next
        });
        attach_effect_cleanup(effect);
    }
}

macro_rules! impl_signal_into_class {
    ($($sig:ident),* $(,)?) => {
        $(
            impl<T> IntoClass for $sig<T>
            where
                T: IntoClassBase + Clone + Send + Sync + 'static,
            {
                fn apply(self, rt: &Runtime, key: NodeKey) {
                    (move || self.get()).apply(rt, key);
                }
            }
        )*
    };
}

impl_signal_into_class!(
    ReadSignal,
    RwSignal,
    Memo,
    ArcReadSignal,
    ArcRwSignal,
    ArcMemo,
);

// ---------------------------------------------------------------------------
// IntoStyle
// ---------------------------------------------------------------------------

/// Static value for a single CSS style property (e.g. `"#2563EB"`, `Some("12px")`, `None`).
pub trait IntoStaticStyleValue: 'static {
    fn into_style_value(self) -> Option<String>;
}

impl IntoStaticStyleValue for &'static str {
    fn into_style_value(self) -> Option<String> {
        Some(self.to_owned())
    }
}

impl IntoStaticStyleValue for String {
    fn into_style_value(self) -> Option<String> {
        Some(self)
    }
}

impl IntoStaticStyleValue for Cow<'static, str> {
    fn into_style_value(self) -> Option<String> {
        Some(self.into_owned())
    }
}

impl IntoStaticStyleValue for i32 {
    fn into_style_value(self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoStaticStyleValue for i64 {
    fn into_style_value(self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoStaticStyleValue for f32 {
    fn into_style_value(self) -> Option<String> {
        Some(self.to_string())
    }
}

impl IntoStaticStyleValue for f64 {
    fn into_style_value(self) -> Option<String> {
        Some(self.to_string())
    }
}

impl<T: IntoStaticStyleValue> IntoStaticStyleValue for Option<T> {
    fn into_style_value(self) -> Option<String> {
        self.and_then(IntoStaticStyleValue::into_style_value)
    }
}

/// Static or reactive value for a `(property, value)` style tuple.
pub trait IntoStylePropValue: 'static {
    fn apply_prop(self, rt: &Runtime, key: NodeKey, prop: String);
}

macro_rules! impl_static_style_prop_value {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoStylePropValue for $ty {
                fn apply_prop(self, rt: &Runtime, key: NodeKey, prop: String) {
                    rt.set_style(key, prop, self.into_style_value());
                }
            }
        )*
    };
}

impl_static_style_prop_value!(&'static str, String, Cow<'static, str>, i32, i64, f32, f64);

impl<T: IntoStaticStyleValue> IntoStylePropValue for Option<T> {
    fn apply_prop(self, rt: &Runtime, key: NodeKey, prop: String) {
        rt.set_style(key, prop, self.into_style_value());
    }
}

impl<F, V> IntoStylePropValue for F
where
    F: FnMut() -> V + 'static,
    V: IntoStaticStyleValue,
{
    fn apply_prop(mut self, rt: &Runtime, key: NodeKey, prop: String) {
        let rt = rt.clone();
        let effect = RenderEffect::new(move |prev: Option<Option<String>>| {
            let next = self().into_style_value();
            if prev.as_ref() != Some(&next) {
                rt.set_style(key, prop.clone(), next.clone());
            }
            next
        });
        attach_effect_cleanup(effect);
    }
}

macro_rules! impl_signal_style_prop_value {
    ($($sig:ident),* $(,)?) => {
        $(
            impl<T> IntoStylePropValue for $sig<T>
            where
                T: IntoStaticStyleValue + Clone + Send + Sync + 'static,
            {
                fn apply_prop(self, rt: &Runtime, key: NodeKey, prop: String) {
                    (move || self.get()).apply_prop(rt, key, prop);
                }
            }
        )*
    };
}

impl_signal_style_prop_value!(
    ReadSignal,
    RwSignal,
    Memo,
    ArcReadSignal,
    ArcRwSignal,
    ArcMemo,
);

/// Style argument accepted by [`crate::html::Element::style`], matching Leptos 0.8 `IntoStyle`:
/// - `.style(("flex-direction", "column"))`
/// - `.style(("color", move || if active.get() { "#2563EB" } else { "#64748B" }))`
/// - `.style("background-color: #fff; padding: 12px;")`
/// - `.style(move || ...)` (reactive inline CSS declaration string with automatic diff/reset)
pub trait IntoStyle: 'static {
    fn scroll_hints(&self) -> (bool, bool) {
        (false, false)
    }

    fn apply(self, rt: &Runtime, key: NodeKey);
}

fn parse_scroll_hints_inline(css: &str) -> (bool, bool) {
    let mut scroll_x = false;
    let mut scroll_y = false;
    for decl in css.split(';') {
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop = prop.trim();
        let val = val.trim();
        let is_scroll = matches!(val, "scroll" | "auto");
        if is_scroll && (prop == "overflow-y" || prop == "overflow") {
            scroll_y = true;
        } else if is_scroll && prop == "overflow-x" {
            scroll_x = true;
        }
    }
    (scroll_x, scroll_y)
}

impl IntoStyle for &'static str {
    fn scroll_hints(&self) -> (bool, bool) {
        parse_scroll_hints_inline(self)
    }

    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_inline_style(key, Some(self.to_owned()));
    }
}

impl IntoStyle for String {
    fn scroll_hints(&self) -> (bool, bool) {
        parse_scroll_hints_inline(self)
    }

    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_inline_style(key, Some(self));
    }
}

impl IntoStyle for Cow<'static, str> {
    fn scroll_hints(&self) -> (bool, bool) {
        parse_scroll_hints_inline(self)
    }

    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_inline_style(key, Some(self.into_owned()));
    }
}

impl<T: IntoStaticStyleValue> IntoStyle for Option<T> {
    fn apply(self, rt: &Runtime, key: NodeKey) {
        rt.set_inline_style(key, self.into_style_value());
    }
}

impl<K, V> IntoStyle for (K, V)
where
    K: AsRef<str> + Into<String> + 'static,
    V: IntoStylePropValue,
{
    fn apply(self, rt: &Runtime, key: NodeKey) {
        self.1.apply_prop(rt, key, self.0.into());
    }
}

impl<F, S> IntoStyle for F
where
    F: FnMut() -> S + 'static,
    S: IntoStaticStyleValue,
{
    fn apply(mut self, rt: &Runtime, key: NodeKey) {
        let rt = rt.clone();
        let effect = RenderEffect::new(move |prev: Option<Option<String>>| {
            let next = self().into_style_value();
            if prev.as_ref() != Some(&next) {
                rt.set_inline_style(key, next.clone());
            }
            next
        });
        attach_effect_cleanup(effect);
    }
}

macro_rules! impl_signal_into_style {
    ($($sig:ident),* $(,)?) => {
        $(
            impl<T> IntoStyle for $sig<T>
            where
                T: IntoStaticStyleValue + Clone + Send + Sync + 'static,
            {
                fn apply(self, rt: &Runtime, key: NodeKey) {
                    (move || self.get()).apply(rt, key);
                }
            }
        )*
    };
}

impl_signal_into_style!(
    ReadSignal,
    RwSignal,
    Memo,
    ArcReadSignal,
    ArcRwSignal,
    ArcMemo,
);
