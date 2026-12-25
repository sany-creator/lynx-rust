//! TASM-thread reactive runtime, op queue, and `lynx_renderer::Handler` / `Mountable` integration.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use any_spawner::Executor;
use lynx_dom::{DomBridge, NodeKey, map_event_to_lynx, map_tag_to_lynx, ua_default_styles};
use lynx_renderer::{Context, Dispatcher, Error, Event, Handler, ListenerFlags, SignId, Status};
#[cfg(not(target_arch = "wasm32"))]
use lynx_renderer::{HostId, Mountable, Renderer, RendererApi};
use reactive_graph::diagnostics::SpecialNonReactiveZone;
use reactive_graph::owner::{Owner, provide_context, use_context};

use crate::ev::LynxEvent;
use crate::view::{ErasedViewState, InsertPos, IntoView};

/// Options passed to [`mount_with_options`] or [`LeptosApp`].
#[derive(Clone, Default)]
pub struct MountOptions {
    /// Compiled Lynx CSS fragments (`application/vnd.lynx.css-fragment+v1`) installed before mount.
    pub compiled_style_sheets: Vec<Vec<u8>>,
    /// Plain CSS stylesheets (`text/css`, supported on hosts advertising `Capabilities::TEXT_CSS`).
    pub text_style_sheets: Vec<String>,
    /// Closures invoked inside the root [`Owner`] before building the root view.
    pub(crate) context_providers: Vec<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for MountOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MountOptions")
            .field("compiled_style_sheets", &self.compiled_style_sheets.len())
            .field("text_style_sheets", &self.text_style_sheets.len())
            .field("context_providers", &self.context_providers.len())
            .finish()
    }
}

impl MountOptions {
    /// Adds a plain `text/css` stylesheet (e.g. `include_str!("app.css")`).
    pub fn with_css(mut self, css: impl Into<String>) -> Self {
        self.text_style_sheets.push(css.into());
        self
    }

    /// Adds a precompiled Lynx CSS fragment (`application/vnd.lynx.css-fragment+v1`).
    pub fn with_compiled_css(mut self, fragment: impl Into<Vec<u8>>) -> Self {
        self.compiled_style_sheets.push(fragment.into());
        self
    }

    /// Provides a `Clone + Send + Sync + 'static` value into the root [`Owner`] context
    /// (`use_context::<T>()`).
    pub fn with_context<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.context_providers.push(Arc::new(move || {
            provide_context(value.clone());
        }));
        self
    }
}

/// Thread-safe handle provided into the root reactive context (`use_lynx_bridge()`) so
/// background threads can hop back onto the TASM thread to update signals and flush effects.
#[derive(Clone)]
pub struct LynxBridge {
    dispatcher: Dispatcher<LeptosHandler>,
}

impl LynxBridge {
    /// Runs `task` on the TASM thread inside the root reactive [`Owner`], then polls pending
    /// reactive effects, applies any resulting Lynx mutations, and flushes.
    pub fn post<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce() + Send + 'static,
    {
        self.dispatcher.post(move |ctx, handler| {
            let _guard = SpecialNonReactiveZone::enter();
            handler.in_root_owner(task);
            handler.drain_and_flush(ctx)
        })
    }

    /// Runs `task` on the TASM thread with direct access to `&mut Context` and `&mut LeptosHandler`,
    /// followed by polling pending reactive effects and flushing.
    pub fn post_with_context<F>(&self, task: F) -> Result<(), Error>
    where
        F: FnOnce(&mut Context, &mut LeptosHandler) -> Result<(), Error> + Send + 'static,
    {
        self.dispatcher.post(move |ctx, handler| {
            let _guard = SpecialNonReactiveZone::enter();
            task(ctx, handler)?;
            handler.drain_and_flush(ctx)
        })
    }

    /// Schedules a reactive effect poll + flush pass on the TASM thread (useful after mutating an
    /// `ArcRwSignal` / `RwSignal` from a background thread).
    pub fn schedule_poll(&self) -> Result<(), Error> {
        self.dispatcher
            .post(|ctx, handler| handler.drain_and_flush(ctx))
    }
}

/// Returns the current renderer's thread-safe [`LynxBridge`] from the reactive context.
pub fn use_lynx_bridge() -> LynxBridge {
    use_context::<LynxBridge>().expect("use_lynx_bridge() called outside a mounted lynx-leptos app")
}

/// Dynamic attribute value queued onto the TASM mutation queue.
#[derive(Clone, Debug, PartialEq)]
pub enum AttrValue {
    Str(String),
    Bool(bool),
    Int(i64),
    Float(f64),
}

pub(crate) enum Op {
    CreateElement {
        key: NodeKey,
        tag: &'static str,
        scroll_x: bool,
        scroll_y: bool,
    },
    CreateText {
        key: NodeKey,
        text: String,
    },
    CreatePlaceholder {
        key: NodeKey,
    },
    SetText {
        key: NodeKey,
        text: String,
    },
    SetStyle {
        key: NodeKey,
        prop: String,
        value: Option<String>,
    },
    SetInlineStyle {
        key: NodeKey,
        css: Option<String>,
    },
    SetAttr {
        key: NodeKey,
        name: String,
        value: Option<AttrValue>,
    },
    AddListener {
        key: NodeKey,
        event_name: &'static str,
        tag: u64,
    },
    AppendChild {
        parent: NodeKey,
        child: NodeKey,
    },
    InsertBefore {
        anchor: NodeKey,
        child: NodeKey,
    },
    DestroySubtree {
        key: NodeKey,
    },
}

#[derive(Default)]
struct ClassState {
    base: Option<String>,
    toggles: Vec<(String, bool)>,
}

impl ClassState {
    fn set_base(&mut self, value: Option<String>) {
        self.base = value;
    }

    fn set_toggle(&mut self, name: &str, active: bool) {
        if let Some((_, flag)) = self.toggles.iter_mut().find(|(n, _)| n == name) {
            *flag = active;
        } else {
            self.toggles.push((name.to_owned(), active));
        }
    }

    fn render(&self) -> Option<String> {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(base) = &self.base {
            for token in base.split_whitespace() {
                if !parts.contains(&token) {
                    parts.push(token);
                }
            }
        }
        for (name, active) in &self.toggles {
            let trimmed = name.trim();
            if *active && !trimmed.is_empty() && !parts.contains(&trimmed) {
                parts.push(trimmed);
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    }
}

type EventCallbackBox = Box<dyn FnMut(LynxEvent)>;

struct RuntimeInner {
    next_key: NodeKey,
    next_listener_tag: u64,
    ops: Vec<Op>,
    callbacks: HashMap<u64, EventCallbackBox>,
    classes: HashMap<NodeKey, ClassState>,
}

impl Default for RuntimeInner {
    fn default() -> Self {
        Self {
            // NodeKey 0 is reserved for `ctx.root()` in `DomBridge::new`.
            next_key: 1,
            next_listener_tag: 1,
            ops: Vec::new(),
            callbacks: HashMap::new(),
            classes: HashMap::new(),
        }
    }
}

/// TASM-thread-local handle used by views and `RenderEffect`s to enqueue Lynx mutations without
/// borrowing `&mut Context` across async effect boundaries.
#[doc(hidden)]
#[derive(Clone)]
pub struct Runtime {
    inner: Rc<RefCell<RuntimeInner>>,
}

impl Runtime {
    pub(crate) fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(RuntimeInner::default())),
        }
    }

    pub(crate) fn alloc_key(&self) -> NodeKey {
        let mut inner = self.inner.borrow_mut();
        let key = inner.next_key;
        inner.next_key = inner.next_key.wrapping_add(1).max(1);
        key
    }

    pub(crate) fn create_element(
        &self,
        tag: &'static str,
        scroll_x: bool,
        scroll_y: bool,
    ) -> NodeKey {
        let key = self.alloc_key();
        self.inner.borrow_mut().ops.push(Op::CreateElement {
            key,
            tag,
            scroll_x,
            scroll_y,
        });
        key
    }

    pub(crate) fn create_text(&self, text: String) -> NodeKey {
        let key = self.alloc_key();
        self.inner
            .borrow_mut()
            .ops
            .push(Op::CreateText { key, text });
        key
    }

    pub(crate) fn create_placeholder(&self) -> NodeKey {
        let key = self.alloc_key();
        self.inner
            .borrow_mut()
            .ops
            .push(Op::CreatePlaceholder { key });
        key
    }

    pub(crate) fn set_text(&self, key: NodeKey, text: String) {
        self.inner.borrow_mut().ops.push(Op::SetText { key, text });
    }

    pub(crate) fn set_style(&self, key: NodeKey, prop: String, value: Option<String>) {
        self.inner
            .borrow_mut()
            .ops
            .push(Op::SetStyle { key, prop, value });
    }

    pub(crate) fn set_inline_style(&self, key: NodeKey, css: Option<String>) {
        self.inner
            .borrow_mut()
            .ops
            .push(Op::SetInlineStyle { key, css });
    }

    pub(crate) fn set_class_base(&self, key: NodeKey, class: Option<String>) {
        let mut inner = self.inner.borrow_mut();
        let rendered = {
            let state = inner.classes.entry(key).or_default();
            state.set_base(class);
            state.render()
        };
        inner.ops.push(Op::SetAttr {
            key,
            name: "class".to_owned(),
            value: rendered.map(AttrValue::Str),
        });
    }

    pub(crate) fn set_class_toggle(&self, key: NodeKey, name: &str, active: bool) {
        let mut inner = self.inner.borrow_mut();
        let rendered = {
            let state = inner.classes.entry(key).or_default();
            state.set_toggle(name, active);
            state.render()
        };
        inner.ops.push(Op::SetAttr {
            key,
            name: "class".to_owned(),
            value: rendered.map(AttrValue::Str),
        });
    }

    pub(crate) fn set_attr(&self, key: NodeKey, name: String, value: Option<AttrValue>) {
        if name == "class" {
            let class = match value {
                Some(AttrValue::Str(s)) => Some(s),
                _ => None,
            };
            self.set_class_base(key, class);
            return;
        }
        if name == "style" {
            let css = match value {
                Some(AttrValue::Str(s)) => Some(s),
                _ => None,
            };
            self.set_inline_style(key, css);
            return;
        }
        self.inner
            .borrow_mut()
            .ops
            .push(Op::SetAttr { key, name, value });
    }

    pub(crate) fn add_listener(
        &self,
        key: NodeKey,
        event_name: &'static str,
        callback: EventCallbackBox,
    ) {
        let mut inner = self.inner.borrow_mut();
        let tag = inner.next_listener_tag;
        inner.next_listener_tag = inner.next_listener_tag.wrapping_add(1).max(1);
        inner.callbacks.insert(tag, callback);
        inner.ops.push(Op::AddListener {
            key,
            event_name,
            tag,
        });
    }

    pub(crate) fn attach(&self, pos: InsertPos, child: NodeKey) {
        match pos {
            InsertPos::Append(parent) => {
                self.inner
                    .borrow_mut()
                    .ops
                    .push(Op::AppendChild { parent, child });
            }
            InsertPos::Before(anchor) => {
                self.inner
                    .borrow_mut()
                    .ops
                    .push(Op::InsertBefore { anchor, child });
            }
        }
    }

    pub(crate) fn insert_before(&self, anchor: NodeKey, child: NodeKey) {
        self.inner
            .borrow_mut()
            .ops
            .push(Op::InsertBefore { anchor, child });
    }

    pub(crate) fn destroy_subtree(&self, key: NodeKey) {
        let mut inner = self.inner.borrow_mut();
        inner.classes.remove(&key);
        inner.ops.push(Op::DestroySubtree { key });
    }

    fn take_ops(&self) -> Vec<Op> {
        std::mem::take(&mut self.inner.borrow_mut().ops)
    }

    fn take_callback(&self, tag: u64) -> Option<EventCallbackBox> {
        self.inner.borrow_mut().callbacks.remove(&tag)
    }

    fn restore_callback(&self, tag: u64, cb: EventCallbackBox) {
        self.inner.borrow_mut().callbacks.insert(tag, cb);
    }

    fn retain_live_callbacks(&self, bridge: &DomBridge) {
        self.inner
            .borrow_mut()
            .callbacks
            .retain(|tag, _| bridge.resolve_tag(*tag).is_some());
    }
}

/// TASM-thread-exclusive Leptos host implementing [`lynx_renderer::Handler`].
///
/// `LeptosHandler` is intentionally `!Send + !Sync`. `lynx-renderer` guarantees it is created,
/// accessed, and dropped strictly on the host's TASM thread while `Renderer<LeptosHandler>`
/// remains `Send + Sync`.
pub struct LeptosHandler {
    root_owner: Owner,
    runtime: Runtime,
    bridge: DomBridge,
    root_state: Option<Box<dyn ErasedViewState>>,
}

impl Drop for LeptosHandler {
    fn drop(&mut self) {
        self.root_owner.cleanup();
        if let Some(state) = self.root_state.take() {
            state.unmount_erased(&self.runtime);
        }
    }
}

impl LeptosHandler {
    fn mount_inner<F, V>(
        ctx: &mut Context,
        dispatcher: Dispatcher<Self>,
        root_view: F,
        options: MountOptions,
    ) -> Result<Self, Error>
    where
        F: FnOnce() -> V,
        V: IntoView,
    {
        // Idempotent global executor setup using per-thread `futures::executor::LocalPool`.
        let _ = Executor::init_futures_executor();

        for fragment in &options.compiled_style_sheets {
            ctx.add_style_sheet("application/vnd.lynx.css-fragment+v1", fragment)?;
        }
        for css in &options.text_style_sheets {
            ctx.add_style_sheet("text/css", css.as_bytes())?;
        }

        let root_owner = Owner::new();
        let runtime = Runtime::new();
        let lynx_bridge = LynxBridge { dispatcher };

        let root_state: Box<dyn ErasedViewState> = root_owner.with(|| {
            provide_context(lynx_bridge);
            for provider in &options.context_providers {
                provider();
            }
            let view = root_view();
            Box::new(view.mount(&runtime, InsertPos::Append(0)))
        });

        let mut handler = Self {
            root_owner,
            runtime,
            bridge: DomBridge::new(ctx.root()),
            root_state: Some(root_state),
        };

        handler.apply_pending_ops(ctx)?;
        Executor::poll_local();
        handler.apply_pending_ops(ctx)?;
        ctx.flush()?;
        Ok(handler)
    }

    /// Runs `f` inside this renderer's root reactive [`Owner`].
    pub fn in_root_owner<R>(&self, f: impl FnOnce() -> R) -> R {
        self.root_owner.with(f)
    }

    /// Polls any pending reactive effects on the TASM thread, applies queued Lynx mutations, and
    /// flushes to the host if anything changed.
    pub fn drain_and_flush(&mut self, ctx: &mut Context) -> Result<(), Error> {
        let mut changed = self.apply_pending_ops(ctx)?;
        // Effects may trigger further effects; bound iterations to avoid infinite loops.
        for _ in 0..32 {
            Executor::poll_local();
            if self.apply_pending_ops(ctx)? {
                changed = true;
            } else {
                break;
            }
        }
        if changed {
            ctx.flush()?;
        }
        Ok(())
    }

    fn apply_pending_ops(&mut self, ctx: &mut Context) -> Result<bool, Error> {
        let ops = self.runtime.take_ops();
        if ops.is_empty() {
            return Ok(false);
        }
        let mut destroyed_any = false;
        for op in ops {
            match op {
                Op::CreateElement {
                    key,
                    tag,
                    scroll_x,
                    scroll_y,
                } => {
                    let mut lynx_tag = map_tag_to_lynx(tag);
                    if lynx_tag == "view" && (scroll_x || scroll_y) {
                        lynx_tag = "scroll-view";
                    }
                    let sign = ctx.create_element(lynx_tag)?;
                    self.bridge.bind(key, sign);
                    if lynx_tag == "text" {
                        self.bridge.mark_text_container(sign);
                    }
                    if scroll_y {
                        ctx.set_attr(sign, "scroll-y", true)?;
                    }
                    if scroll_x {
                        ctx.set_attr(sign, "scroll-x", true)?;
                    }
                    let defaults = ua_default_styles(tag);
                    if !defaults.is_empty() {
                        for &(prop, val) in defaults {
                            ctx.set_style(sign, prop, val)?;
                        }
                        self.bridge.set_ua_styles(sign, defaults);
                    }
                }
                Op::CreateText { key, text } => {
                    let sign = ctx.create_raw_text(&text)?;
                    self.bridge.bind(key, sign);
                    self.bridge.mark_raw_text(sign);
                }
                Op::CreatePlaceholder { key } => {
                    let sign = ctx.create_element("view")?;
                    ctx.set_style(sign, "display", "none")?;
                    self.bridge.bind(key, sign);
                }
                Op::SetText { key, text } => {
                    if let Some(sign) = self.bridge.sign_for(key) {
                        ctx.set_raw_text(sign, &text)?;
                    }
                }
                Op::SetStyle { key, prop, value } => {
                    if let Some(sign) = self.bridge.sign_for(key) {
                        match value {
                            Some(v) if !v.trim().is_empty() => {
                                ctx.set_style(sign, &prop, v.as_str())?
                            }
                            _ => self.reset_style_or_ua_default(ctx, sign, &prop)?,
                        }
                    }
                }
                Op::SetInlineStyle { key, css } => {
                    if let Some(sign) = self.bridge.sign_for(key) {
                        self.apply_inline_style_str(ctx, sign, css.as_deref())?;
                    }
                }
                Op::SetAttr { key, name, value } => {
                    if let Some(sign) = self.bridge.sign_for(key) {
                        match value {
                            Some(AttrValue::Str(s)) => ctx.set_attr(sign, &name, s.as_str())?,
                            Some(AttrValue::Bool(b)) => ctx.set_attr(sign, &name, b)?,
                            Some(AttrValue::Int(i)) => ctx.set_attr(sign, &name, i)?,
                            Some(AttrValue::Float(f)) => ctx.set_attr(sign, &name, f)?,
                            None => ctx.remove_attr(sign, &name)?,
                        }
                    }
                }
                Op::AddListener {
                    key,
                    event_name,
                    tag,
                } => {
                    if let Some(sign) = self.bridge.sign_for(key) {
                        let lynx_event = map_event_to_lynx(event_name);
                        if let Some(old_id) = self.bridge.take_listener(key, event_name) {
                            ctx.remove_event_listener(old_id)?;
                        }
                        let listener_id =
                            ctx.add_event_listener(sign, lynx_event, ListenerFlags::BUBBLE, tag)?;
                        self.bridge
                            .register_listener(key, event_name, tag, listener_id);
                    }
                }
                Op::AppendChild { parent, child } => {
                    if let (Some(parent_sign), Some(child_sign)) =
                        (self.bridge.sign_for(parent), self.bridge.sign_for(child))
                    {
                        let dom_child =
                            self.prepare_child_for_parent(ctx, parent_sign, child_sign)?;
                        ctx.append_child(parent_sign, dom_child)?;
                    }
                }
                Op::InsertBefore { anchor, child } => {
                    if let (Some(anchor_sign), Some(child_sign)) =
                        (self.bridge.sign_for(anchor), self.bridge.sign_for(child))
                    {
                        let dom_anchor = self.bridge.dom_sign(anchor_sign);
                        let parent = ctx.parent(dom_anchor)?.ok_or_else(|| {
                            Error::new(
                                Status::InvalidOperation,
                                "cannot insert_before a detached anchor",
                            )
                        })?;
                        let dom_child = self.prepare_child_for_parent(ctx, parent, child_sign)?;
                        ctx.insert_before(dom_anchor, dom_child)?;
                    }
                }
                Op::DestroySubtree { key } => {
                    if let Some(sign) = self.bridge.sign_for(key) {
                        self.destroy_subtree(ctx, sign)?;
                        destroyed_any = true;
                    }
                }
            }
        }
        if destroyed_any {
            self.runtime.retain_live_callbacks(&self.bridge);
        }
        Ok(true)
    }

    fn reset_style_or_ua_default(
        &self,
        ctx: &mut Context,
        sign: SignId,
        prop: &str,
    ) -> Result<(), Error> {
        if let Some(default_val) = self.bridge.ua_default_style(sign, prop) {
            ctx.set_style(sign, prop, default_val)
        } else {
            ctx.reset_style(sign, prop)
        }
    }

    fn apply_inline_style_str(
        &mut self,
        ctx: &mut Context,
        sign: SignId,
        style: Option<&str>,
    ) -> Result<(), Error> {
        let mut next_props: Vec<String> = Vec::new();
        let mut next_set: HashSet<String> = HashSet::new();

        if let Some(css) = style {
            for decl in css.split(';') {
                let decl = decl.trim();
                if decl.is_empty() {
                    continue;
                }
                let Some((prop, val)) = decl.split_once(':') else {
                    continue;
                };
                let prop = prop.trim();
                let val = val.trim();
                if prop.is_empty() {
                    continue;
                }
                if val.is_empty() {
                    self.reset_style_or_ua_default(ctx, sign, prop)?;
                } else {
                    ctx.set_style(sign, prop, val)?;
                    if next_set.insert(prop.to_owned()) {
                        next_props.push(prop.to_owned());
                    }
                }
            }
        }

        let removed: Vec<String> = self
            .bridge
            .applied_styles(sign)
            .iter()
            .filter(|p| !next_set.contains(*p))
            .cloned()
            .collect();
        for old_prop in removed {
            self.reset_style_or_ua_default(ctx, sign, &old_prop)?;
        }

        self.bridge.set_applied_styles(sign, next_props);
        Ok(())
    }

    fn prepare_child_for_parent(
        &mut self,
        ctx: &mut Context,
        parent: SignId,
        child: SignId,
    ) -> Result<SignId, Error> {
        if self.bridge.is_raw_text(child) && !self.bridge.is_text_container(parent) {
            if let Some(existing_wrapper) = self.bridge.text_wrapper(child) {
                return Ok(existing_wrapper);
            }
            let wrapper = ctx.create_element("text")?;
            ctx.append_child(wrapper, child)?;
            self.bridge.register_text_wrapper(child, wrapper);
            return Ok(wrapper);
        }
        Ok(self.bridge.dom_sign(child))
    }

    fn destroy_subtree(&mut self, ctx: &mut Context, sign: SignId) -> Result<(), Error> {
        let dom_sign = self.bridge.dom_sign(sign);
        let mut stack = vec![dom_sign];
        let mut visited = Vec::new();
        while let Some(curr) = stack.pop() {
            visited.push(curr);
            let mut child = ctx.first_child(curr)?;
            while let Some(c) = child {
                let next = ctx.next_sibling(c)?;
                stack.push(c);
                child = next;
            }
        }
        ctx.destroy_node(dom_sign)?;
        for dead in visited {
            self.bridge.forget_sign(dead);
        }
        Ok(())
    }
}

impl Handler for LeptosHandler {
    fn on_event(&mut self, ctx: &mut Context, event: Event<'_>) -> Result<(), Error> {
        match event {
            Event::Dom(mut dom) => {
                if self.bridge.resolve_tag(dom.tag).is_none() {
                    return Ok(());
                }
                let Some(mut cb) = self.runtime.take_callback(dom.tag) else {
                    return Ok(());
                };
                let (ev, stopped) = LynxEvent::new(
                    dom.name.to_owned(),
                    dom.payload.content_type.to_owned(),
                    dom.payload.bytes.to_vec(),
                    dom.timestamp_ms,
                );
                {
                    let _guard = SpecialNonReactiveZone::enter();
                    self.root_owner.with(|| cb(ev));
                }
                // Restore callback only if the listener is still alive (the callback itself may
                // have torn down its own subtree).
                if self.bridge.resolve_tag(dom.tag).is_some() {
                    self.runtime.restore_callback(dom.tag, cb);
                }
                if stopped.get() {
                    dom.stop_propagation();
                }
                self.drain_and_flush(ctx)?;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Mountable static Leptos application bundling a root view function and [`MountOptions`].
#[cfg(not(target_arch = "wasm32"))]
pub struct LeptosApp<F> {
    root_view: F,
    options: MountOptions,
}

#[cfg(not(target_arch = "wasm32"))]
impl<F: Clone> Clone for LeptosApp<F> {
    fn clone(&self) -> Self {
        Self {
            root_view: self.root_view.clone(),
            options: self.options.clone(),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<F, V> LeptosApp<F>
where
    F: Fn() -> V + Send + Clone + 'static,
    V: IntoView,
{
    pub fn new(root_view: F) -> Self {
        Self {
            root_view,
            options: MountOptions::default(),
        }
    }

    pub fn with_options(mut self, options: MountOptions) -> Self {
        self.options = options;
        self
    }

    pub fn with_css(mut self, css: impl Into<String>) -> Self {
        self.options = self.options.with_css(css);
        self
    }

    pub fn with_compiled_css(mut self, fragment: impl Into<Vec<u8>>) -> Self {
        self.options = self.options.with_compiled_css(fragment);
        self
    }

    pub fn with_context<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.options = self.options.with_context(value);
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<F, V> Mountable for LeptosApp<F>
where
    F: Fn() -> V + Send + Clone + 'static,
    V: IntoView,
{
    type Handler = LeptosHandler;

    fn mount(self, api: &RendererApi, host: HostId) -> Result<Renderer<Self::Handler>, Error> {
        mount_with_options(api, host, self.root_view, self.options)
    }

    fn try_clone(&self) -> Option<Self> {
        Some(self.clone())
    }
}

/// Mounts a Leptos root view onto any Lynx [`HostId`] via [`RendererApi`].
///
/// Callable from **any thread**. The returned [`Renderer<LeptosHandler>`] is `Send + Sync`, while
/// the reactive graph lives and drops strictly on the host's TASM thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn mount<F, V>(
    api: &RendererApi,
    host: HostId,
    root_view: F,
) -> Result<Renderer<LeptosHandler>, Error>
where
    F: FnOnce() -> V + Send + 'static,
    V: IntoView,
{
    mount_with_options(api, host, root_view, MountOptions::default())
}

/// Mounts a Leptos root view with additional [`MountOptions`] (e.g. compiled stylesheets).
#[cfg(not(target_arch = "wasm32"))]
pub fn mount_with_options<F, V>(
    api: &RendererApi,
    host: HostId,
    root_view: F,
    options: MountOptions,
) -> Result<Renderer<LeptosHandler>, Error>
where
    F: FnOnce() -> V + Send + 'static,
    V: IntoView,
{
    api.create_renderer(host, move |ctx, dispatcher| {
        LeptosHandler::mount_inner(ctx, dispatcher, root_view, options)
    })
}

#[doc(hidden)]
pub fn mount_handler<F, V>(
    ctx: &mut Context,
    dispatcher: Dispatcher<LeptosHandler>,
    root_view: F,
    options: MountOptions,
) -> Result<LeptosHandler, Error>
where
    F: FnOnce() -> V,
    V: IntoView,
{
    LeptosHandler::mount_inner(ctx, dispatcher, root_view, options)
}
