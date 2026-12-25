//! Leptos 0.8-compatible HTML element builders (`div`, `button`, `p`, `span`, ...) and
//! native Lynx element constructors (`view`, `text`, `image`, `scroll_view`, `el`).
//!
//! All element builders share a single concrete [`Element`] type (zero type parameters), keeping
//! compile times fast while preserving Leptos 0.8's `.child(...)`, `.class(...)`, `.style(...)`,
//! `.attr(...)`, `.id(...)`, and `.on(ev::..., ...)` chaining ergonomics.

use lynx_dom::NodeKey;
use reactive_graph::owner::Owner;

use crate::attr::{IntoAttrValue, IntoClass, IntoStyle};
use crate::ev::{EventDescriptor, LynxEvent};
use crate::runtime::Runtime;
use crate::view::{ErasedViewState, InsertPos, IntoView, ViewState};

type ElementHook = Box<dyn FnOnce(&Runtime, NodeKey)>;
type ChildMountFn = Box<dyn FnOnce(&Runtime, InsertPos) -> Box<dyn ErasedViewState>>;

/// Concrete HTML / Lynx element builder.
pub struct Element {
    tag: &'static str,
    scroll_x: bool,
    scroll_y: bool,
    hooks: Vec<ElementHook>,
    children: Vec<ChildMountFn>,
}

impl Element {
    /// Creates an element builder for any HTML or native Lynx tag name.
    pub fn new(tag: &'static str) -> Self {
        Self {
            tag,
            scroll_x: false,
            scroll_y: false,
            hooks: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Appends one child (or a tuple of children `(a, b, c)`) to this element, matching Leptos 0.8.
    pub fn child(mut self, child: impl IntoView) -> Self {
        self.children
            .push(Box::new(move |rt, pos| Box::new(child.mount(rt, pos))));
        self
    }

    /// Sets a CSS class string or toggles a class reactively, matching Leptos 0.8:
    /// - `.class("btn primary")`
    /// - `.class(("active", move || is_active.get()))`
    /// - `.class(move || ...)`
    pub fn class(mut self, class: impl IntoClass) -> Self {
        self.hooks
            .push(Box::new(move |rt, key| class.apply(rt, key)));
        self
    }

    /// Sets an inline CSS style declaration or a single property pair, matching Leptos 0.8:
    /// - `.style(("flex-direction", "column"))`
    /// - `.style(("color", move || ...))`
    /// - `.style("padding: 12px; color: #111;")`
    pub fn style(mut self, style: impl IntoStyle) -> Self {
        let (sx, sy) = style.scroll_hints();
        self.scroll_x |= sx;
        self.scroll_y |= sy;
        self.hooks
            .push(Box::new(move |rt, key| style.apply(rt, key)));
        self
    }

    /// Sets any HTML or Lynx attribute by key and static/reactive value, matching Leptos 0.8.
    pub fn attr(mut self, name: impl Into<String>, value: impl IntoAttrValue) -> Self {
        let name = name.into();
        self.hooks
            .push(Box::new(move |rt, key| value.apply(rt, key, name)));
        self
    }

    /// Registers a typed DOM event listener, matching Leptos 0.8 `.on(ev::click, ...)`.
    pub fn on<E, F>(mut self, _event: E, cb: F) -> Self
    where
        E: EventDescriptor,
        F: FnMut(LynxEvent) + 'static,
    {
        self.hooks.push(Box::new(move |rt, key| {
            rt.add_listener(key, E::NAME, Box::new(cb))
        }));
        self
    }

    /// Sets the `id` attribute.
    pub fn id(self, value: impl IntoAttrValue) -> Self {
        self.attr("id", value)
    }

    /// Sets the `disabled` attribute.
    pub fn disabled(self, value: impl IntoAttrValue) -> Self {
        self.attr("disabled", value)
    }

    /// Sets the `value` attribute (for `input` elements).
    pub fn value(self, value: impl IntoAttrValue) -> Self {
        self.attr("value", value)
    }

    /// Sets the `placeholder` attribute (for `input` elements).
    pub fn placeholder(self, value: impl IntoAttrValue) -> Self {
        self.attr("placeholder", value)
    }

    /// Sets the `src` attribute (for `img` / `image` elements).
    pub fn src(self, value: impl IntoAttrValue) -> Self {
        self.attr("src", value)
    }

    /// Sets the `title` attribute.
    pub fn title(self, value: impl IntoAttrValue) -> Self {
        self.attr("title", value)
    }

    /// Sets the `hidden` attribute.
    pub fn hidden(self, value: impl IntoAttrValue) -> Self {
        self.attr("hidden", value)
    }

    /// Sets the `type` attribute.
    pub fn r#type(self, value: impl IntoAttrValue) -> Self {
        self.attr("type", value)
    }

    /// Sets the `aria-label` attribute.
    pub fn aria_label(self, value: impl IntoAttrValue) -> Self {
        self.attr("aria-label", value)
    }
}

/// Retained state for a mounted [`Element`].
pub struct ElementState {
    key: NodeKey,
    owner: Owner,
    children: Vec<Box<dyn ErasedViewState>>,
}

impl ViewState for ElementState {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        rt.insert_before(anchor, self.key);
    }

    fn unmount(self, rt: &Runtime) {
        // Dispose this element's reactive owner first so attribute/style/child effects stop before
        // tearing down the engine subtree.
        self.owner.cleanup();
        for child in self.children {
            child.unmount_erased(rt);
        }
        rt.destroy_subtree(self.key);
    }
}

impl IntoView for Element {
    type State = ElementState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let key = rt.create_element(self.tag, self.scroll_x, self.scroll_y);
        let parent_owner = Owner::current().unwrap_or_default();
        let owner = parent_owner.child();
        let children = owner.with(|| {
            for hook in self.hooks {
                hook(rt, key);
            }
            self.children
                .into_iter()
                .map(|mount_child| mount_child(rt, InsertPos::Append(key)))
                .collect()
        });
        rt.attach(pos, key);
        ElementState {
            key,
            owner,
            children,
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        // Mount replacement immediately before the old element, then unmount the old element.
        let replacement = self.mount(rt, InsertPos::Before(state.key));
        let old = std::mem::replace(state, replacement);
        old.unmount(rt);
    }
}

/// Creates a custom or native Lynx element builder by tag name (e.g. `el("scroll-view")`).
pub fn el(tag: &'static str) -> Element {
    Element::new(tag)
}

macro_rules! define_elements {
    ($(($fn_name:ident, $tag:literal)),* $(,)?) => {
        $(
            pub fn $fn_name() -> Element {
                Element::new($tag)
            }
        )*
    };
}

define_elements!(
    // Standard HTML container elements
    (div, "div"),
    (main, "main"),
    (section, "section"),
    (header, "header"),
    (footer, "footer"),
    (nav, "nav"),
    (article, "article"),
    (aside, "aside"),
    (button, "button"),
    (form, "form"),
    (ul, "ul"),
    (ol, "ol"),
    (li, "li"),
    (a, "a"),
    // Semantic description lists & outputs mapped to Lynx-compatible HTML tags
    (dl, "div"),
    (dt, "span"),
    (dd, "span"),
    (output, "span"),
    // Standard HTML text elements
    (p, "p"),
    (span, "span"),
    (label, "label"),
    (h1, "h1"),
    (h2, "h2"),
    (h3, "h3"),
    (h4, "h4"),
    (h5, "h5"),
    (h6, "h6"),
    (strong, "strong"),
    (em, "em"),
    (b, "b"),
    (i, "i"),
    (code, "code"),
    (pre, "pre"),
    (small, "small"),
    // Media & form controls
    (img, "img"),
    (input, "input"),
    // Native Lynx elements
    (view, "view"),
    (text, "text"),
    (image, "image"),
    (scroll_view, "scroll-view"),
);
