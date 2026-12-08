//! Direct `dioxus_core::WriteMutations` implementation backed by `lynx_native_renderer::Context`.
//!
//! No shadow DOM tree or intermediate command buffer: Lynx C++ is the Single Source of Truth
//! for tree topology (`insert_before`, `insert_after`, `destroy_node`). We keep only the minimal
//! `ElementId -> SignId` mapping, listener routing table, and inline-style diff state.

use std::collections::{HashMap, HashSet};

use dioxus_core::{
    AttributeValue, ElementId, Template, TemplateAttribute, TemplateNode, WriteMutations,
};
use lynx_native_renderer::{Context, Error, ListenerFlags, ListenerId, SignId, Status, Value};

use crate::stylesheet::{StyleSheetEngine, parse_declarations};

#[derive(Debug)]
struct StackEntry {
    root: SignId,
    paths: HashMap<Vec<u8>, SignId>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ListenerBinding {
    pub(crate) element: ElementId,
    pub(crate) dioxus_name: &'static str,
    pub(crate) listener: ListenerId,
}

/// Maps HTML / Dioxus element tags onto native Lynx element tags.
/// Native Lynx tags (`view`, `text`, `image`, `scroll-view`, `input`, `list`, ...) pass through.
pub(crate) fn map_tag_to_lynx(tag: &str) -> &str {
    match tag {
        "div" | "section" | "main" | "header" | "footer" | "nav" | "article" | "aside"
        | "button" | "form" | "ul" | "ol" | "li" | "a" => "view",
        "p" | "span" | "label" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "strong" | "em"
        | "b" | "i" | "code" | "pre" | "small" => "text",
        "img" => "image",
        other => other,
    }
}

/// Typographic UA default styles for semantic HTML text elements (no forced browser margins).
fn ua_default_styles(tag: &str) -> &'static [(&'static str, &'static str)] {
    match tag {
        "h1" => &[("font-size", "32px"), ("font-weight", "bold")],
        "h2" => &[("font-size", "24px"), ("font-weight", "bold")],
        "h3" => &[("font-size", "19px"), ("font-weight", "bold")],
        "h4" => &[("font-size", "16px"), ("font-weight", "bold")],
        "h5" => &[("font-size", "13px"), ("font-weight", "bold")],
        "h6" => &[("font-size", "11px"), ("font-weight", "bold")],
        "strong" | "b" => &[("font-weight", "bold")],
        "em" | "i" => &[("font-style", "italic")],
        "small" => &[("font-size", "12px")],
        _ => &[],
    }
}

/// Maps HTML / Dioxus event names (with or without leading `"on"`) onto native Lynx event names.
pub(crate) fn map_event_to_lynx(name: &str) -> &str {
    let bare = name.strip_prefix("on").unwrap_or(name);
    match bare {
        "click" => "tap",
        "mousedown" | "pointerdown" => "touchstart",
        "mousemove" | "pointermove" => "touchmove",
        "mouseup" | "pointerup" => "touchend",
        "pointercancel" => "touchcancel",
        "contextmenu" => "longpress",
        other => other,
    }
}

#[derive(Default)]
struct ElementStyleMeta {
    html_tag: String,
    id: Option<String>,
    classes: Vec<String>,
    ua_styles: &'static [(&'static str, &'static str)],
    sheet_styles: HashMap<String, String>,
    inline_attr_styles: HashMap<String, String>,
    inline_prop_styles: HashMap<String, String>,
}

impl ElementStyleMeta {
    fn effective_style(&self, prop: &str) -> Option<&str> {
        if let Some(v) = self.inline_prop_styles.get(prop) {
            return Some(v.as_str());
        }
        if let Some(v) = self.inline_attr_styles.get(prop) {
            return Some(v.as_str());
        }
        if let Some(v) = self.sheet_styles.get(prop) {
            return Some(v.as_str());
        }
        self.ua_styles
            .iter()
            .find(|&&(p, _)| p == prop)
            .map(|&(_, v)| v)
    }
}

/// Persistent TASM-thread state bridging Dioxus `ElementId`s to Lynx `SignId`s.
pub(crate) struct BridgeState {
    nodes: HashMap<ElementId, SignId>,
    /// Reverse lookup to clean up listener/style bookkeeping when a subtree is destroyed.
    sign_to_element: HashMap<SignId, ElementId>,
    stack: Vec<StackEntry>,
    /// `(ElementId, dioxus_event_name) -> event_tag`
    listeners_by_key: HashMap<(ElementId, &'static str), u64>,
    /// `event_tag -> ListenerBinding` (used for O(1) event routing on `Event::Dom`)
    listeners_by_tag: HashMap<u64, ListenerBinding>,
    next_tag: u64,
    /// Fallback `text/css` stylesheet engine for hosts without native `Capabilities::TEXT_CSS`.
    stylesheet: StyleSheetEngine,
    /// Per-element layered style bookkeeping (UA < stylesheet < `style="..."` < `ns="style"`).
    style_meta: HashMap<SignId, ElementStyleMeta>,
    /// Lynx `<text>` elements that may directly host `raw-text` children.
    text_containers: HashSet<SignId>,
    /// Lynx `raw-text` nodes (wrapped in an auto-created `<text>` if attached to a non-`<text>`).
    raw_texts: HashSet<SignId>,
    /// Maps a bare `raw-text` `SignId` to its auto-created `<text>` wrapper `SignId`.
    text_wrappers: HashMap<SignId, SignId>,
    /// Elements that registered `onmounted` and need a synthetic `mounted` event after commit.
    pending_mounted: Vec<ElementId>,
}

impl BridgeState {
    pub(crate) fn new(root: SignId, stylesheet: StyleSheetEngine) -> Self {
        let mut nodes = HashMap::new();
        nodes.insert(ElementId(0), root);
        let mut sign_to_element = HashMap::new();
        sign_to_element.insert(root, ElementId(0));
        Self {
            nodes,
            sign_to_element,
            stack: Vec::new(),
            listeners_by_key: HashMap::new(),
            listeners_by_tag: HashMap::new(),
            next_tag: 1,
            stylesheet,
            style_meta: HashMap::new(),
            text_containers: HashSet::new(),
            raw_texts: HashSet::new(),
            text_wrappers: HashMap::new(),
            pending_mounted: Vec::new(),
        }
    }

    pub(crate) fn take_pending_mounted(&mut self) -> Vec<ElementId> {
        std::mem::take(&mut self.pending_mounted)
    }

    /// Returns the sign occupying the slot in its parent's Lynx tree (the auto-created `<text>`
    /// wrapper if `sign` is a wrapped `raw-text`, otherwise `sign` itself).
    fn dom_sign(&self, sign: SignId) -> SignId {
        self.text_wrappers.get(&sign).copied().unwrap_or(sign)
    }

    pub(crate) fn resolve_tag(&self, tag: u64) -> Option<ListenerBinding> {
        self.listeners_by_tag.get(&tag).copied()
    }

    pub(crate) fn sign_for(&self, id: ElementId) -> Option<SignId> {
        self.nodes.get(&id).copied()
    }

    fn bind(&mut self, id: ElementId, sign: SignId) {
        if let Some(old) = self.nodes.insert(id, sign) {
            if old != sign {
                self.sign_to_element.remove(&old);
            }
        }
        self.sign_to_element.insert(sign, id);
    }

    fn forget_sign_bookkeeping(&mut self, sign: SignId) {
        self.style_meta.remove(&sign);
        self.text_containers.remove(&sign);
        self.raw_texts.remove(&sign);
        self.text_wrappers.remove(&sign);
        if let Some(element) = self.sign_to_element.remove(&sign) {
            if self.nodes.get(&element) == Some(&sign) {
                self.nodes.remove(&element);
            }
            let tags_to_remove: Vec<(u64, &'static str)> = self
                .listeners_by_tag
                .iter()
                .filter_map(|(&tag, b)| {
                    if b.element == element {
                        Some((tag, b.dioxus_name))
                    } else {
                        None
                    }
                })
                .collect();
            for (tag, name) in tags_to_remove {
                self.listeners_by_tag.remove(&tag);
                self.listeners_by_key.remove(&(element, name));
            }
        }
    }

    fn alloc_tag(&mut self) -> u64 {
        let tag = self.next_tag;
        self.next_tag = self.next_tag.wrapping_add(1).max(1);
        tag
    }
}

/// Ephemeral `WriteMutations` sink borrowing `(&mut BridgeState, &mut Context)` for a single
/// `VirtualDom::rebuild` or `VirtualDom::render_immediate` pass.
pub(crate) struct MutationWriter<'a> {
    state: &'a mut BridgeState,
    ctx: &'a mut Context,
    error: Option<Error>,
}

impl<'a> MutationWriter<'a> {
    pub(crate) fn new(state: &'a mut BridgeState, ctx: &'a mut Context) -> Self {
        Self {
            state,
            ctx,
            error: None,
        }
    }

    pub(crate) fn finish(self) -> Result<(), Error> {
        match self.error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn run(&mut self, f: impl FnOnce(&mut Self) -> Result<(), Error>) {
        if self.error.is_some() {
            return;
        }
        if let Err(err) = f(self) {
            self.error = Some(err);
        }
    }

    fn node(&self, id: ElementId) -> Result<SignId, Error> {
        self.state.nodes.get(&id).copied().ok_or_else(|| {
            Error::new(
                Status::InvalidHandle,
                format!("unknown Dioxus ElementId({})", id.0),
            )
        })
    }

    fn pop_nodes(&mut self, count: usize) -> Result<Vec<SignId>, Error> {
        if self.state.stack.len() < count {
            return Err(Error::new(
                Status::InvalidOperation,
                format!(
                    "Dioxus mutation stack underflow: need {count}, have {}",
                    self.state.stack.len()
                ),
            ));
        }
        let split = self.state.stack.len() - count;
        Ok(self
            .state
            .stack
            .drain(split..)
            .map(|entry| entry.root)
            .collect())
    }

    fn create_placeholder_sign(&mut self) -> Result<SignId, Error> {
        let sign = self.ctx.create_element("view")?;
        self.ctx.set_style(sign, "display", "none")?;
        Ok(sign)
    }

    fn create_lynx_element(
        &mut self,
        tag: &str,
        attrs: &[TemplateAttribute],
    ) -> Result<SignId, Error> {
        let mut lynx_tag = map_tag_to_lynx(tag);
        let mut scroll_x = false;
        let mut scroll_y = false;
        if lynx_tag == "view" {
            for attr in attrs {
                if let TemplateAttribute::Static {
                    name,
                    value,
                    namespace: Some("style"),
                } = attr
                {
                    let is_scroll = matches!(*value, "scroll" | "auto");
                    if is_scroll && *name == "overflow-y" {
                        scroll_y = true;
                    } else if is_scroll && *name == "overflow-x" {
                        scroll_x = true;
                    } else if is_scroll && *name == "overflow" {
                        scroll_y = true;
                    }
                }
            }
            if scroll_x || scroll_y {
                lynx_tag = "scroll-view";
            }
        }

        let sign = self.ctx.create_element(lynx_tag)?;
        if lynx_tag == "text" {
            self.state.text_containers.insert(sign);
        }
        if scroll_y {
            self.ctx.set_attr(sign, "scroll-y", true)?;
        }
        if scroll_x {
            self.ctx.set_attr(sign, "scroll-x", true)?;
        }

        let defaults = ua_default_styles(tag);
        let sheet_styles = if self.state.stylesheet.is_empty() {
            HashMap::new()
        } else {
            self.state.stylesheet.resolve(tag, None, &[])
        };

        let mut meta = ElementStyleMeta {
            html_tag: tag.to_owned(),
            ua_styles: defaults,
            sheet_styles,
            ..Default::default()
        };

        let mut initial_props: HashSet<String> = HashSet::new();
        for &(prop, _) in defaults {
            initial_props.insert(prop.to_owned());
        }
        for prop in meta.sheet_styles.keys() {
            initial_props.insert(prop.clone());
        }
        for prop in &initial_props {
            if let Some(val) = meta.effective_style(prop) {
                self.ctx.set_style(sign, prop, val)?;
            }
        }
        // Keep metadata whenever UA defaults exist or a fallback stylesheet is active.
        if !defaults.is_empty() || !self.state.stylesheet.is_empty() {
            self.state.style_meta.insert(sign, meta);
        } else {
            meta.html_tag.clear();
        }
        Ok(sign)
    }

    fn create_lynx_raw_text(&mut self, text: &str) -> Result<SignId, Error> {
        let sign = self.ctx.create_raw_text(text)?;
        self.state.raw_texts.insert(sign);
        Ok(sign)
    }

    /// Prepares `child` to be attached under `parent`, auto-wrapping bare `raw-text` in a Lynx
    /// `<text>` element when `parent` is not itself a `<text>` container (e.g. `button { "+1" }`).
    fn prepare_child_for_parent(&mut self, parent: SignId, child: SignId) -> Result<SignId, Error> {
        if self.state.raw_texts.contains(&child) && !self.state.text_containers.contains(&parent) {
            if let Some(&existing_wrapper) = self.state.text_wrappers.get(&child) {
                return Ok(existing_wrapper);
            }
            let wrapper = self.ctx.create_element("text")?;
            self.state.text_containers.insert(wrapper);
            self.ctx.append_child(wrapper, child)?;
            self.state.text_wrappers.insert(child, wrapper);
            return Ok(wrapper);
        }
        Ok(self.state.dom_sign(child))
    }

    fn append_prepared(&mut self, parent: SignId, child: SignId) -> Result<(), Error> {
        let dom_child = self.prepare_child_for_parent(parent, child)?;
        self.ctx.append_child(parent, dom_child)
    }

    fn insert_before_prepared(&mut self, anchor: SignId, child: SignId) -> Result<(), Error> {
        let dom_anchor = self.state.dom_sign(anchor);
        let parent = self.ctx.parent(dom_anchor)?.ok_or_else(|| {
            Error::new(
                Status::InvalidOperation,
                "cannot insert_before a detached anchor",
            )
        })?;
        let dom_child = self.prepare_child_for_parent(parent, child)?;
        self.ctx.insert_before(dom_anchor, dom_child)
    }

    fn insert_after_prepared(&mut self, anchor: SignId, child: SignId) -> Result<SignId, Error> {
        let dom_anchor = self.state.dom_sign(anchor);
        let parent = self.ctx.parent(dom_anchor)?.ok_or_else(|| {
            Error::new(
                Status::InvalidOperation,
                "cannot insert_after a detached anchor",
            )
        })?;
        let dom_child = self.prepare_child_for_parent(parent, child)?;
        self.ctx.insert_after(dom_anchor, dom_child)?;
        Ok(dom_child)
    }

    fn lower_template_node(
        &mut self,
        node: &TemplateNode,
        path: &mut Vec<u8>,
        paths: &mut HashMap<Vec<u8>, SignId>,
    ) -> Result<SignId, Error> {
        let sign = match node {
            TemplateNode::Element {
                tag,
                namespace: _,
                attrs,
                children,
            } => {
                let sign = self.create_lynx_element(tag, attrs)?;
                for attr in *attrs {
                    if let TemplateAttribute::Static {
                        name,
                        value,
                        namespace,
                    } = attr
                    {
                        match *namespace {
                            Some("style") => {
                                self.apply_style_prop(sign, name, Some(*value))?;
                            }
                            None => {
                                self.apply_static_attr(sign, name, value)?;
                            }
                            Some(_) => {}
                        }
                    }
                }
                for (index, child) in children.iter().enumerate() {
                    let idx = u8::try_from(index).map_err(|_| {
                        Error::new(
                            Status::ResourceExhausted,
                            "template element has more than 255 children",
                        )
                    })?;
                    path.push(idx);
                    let child_sign = self.lower_template_node(child, path, paths)?;
                    path.pop();
                    self.append_prepared(sign, child_sign)?;
                }
                sign
            }
            TemplateNode::Text { text } => self.create_lynx_raw_text(text)?,
            TemplateNode::Dynamic { .. } => self.create_placeholder_sign()?,
        };
        paths.insert(path.clone(), sign);
        Ok(sign)
    }

    fn reconcile_style_props<I>(&mut self, sign: SignId, props: I) -> Result<(), Error>
    where
        I: IntoIterator<Item = String>,
    {
        for prop in props {
            let effective = self
                .state
                .style_meta
                .get(&sign)
                .and_then(|meta| meta.effective_style(&prop))
                .map(str::to_owned);
            match effective {
                Some(val) => self.ctx.set_style(sign, &prop, val.as_str())?,
                None => self.ctx.reset_style(sign, &prop)?,
            }
        }
        Ok(())
    }

    fn refresh_stylesheet_styles(&mut self, sign: SignId) -> Result<(), Error> {
        if self.state.stylesheet.is_empty() {
            return Ok(());
        }
        let Some(meta) = self.state.style_meta.get_mut(&sign) else {
            return Ok(());
        };
        let next_sheet =
            self.state
                .stylesheet
                .resolve(&meta.html_tag, meta.id.as_deref(), &meta.classes);
        let mut affected: HashSet<String> = HashSet::new();
        for (k, old_v) in &meta.sheet_styles {
            if next_sheet.get(k) != Some(old_v) {
                affected.insert(k.clone());
            }
        }
        for (k, new_v) in &next_sheet {
            if meta.sheet_styles.get(k) != Some(new_v) {
                affected.insert(k.clone());
            }
        }
        meta.sheet_styles = next_sheet;
        self.reconcile_style_props(sign, affected)
    }

    fn apply_style_prop(
        &mut self,
        sign: SignId,
        prop: &str,
        value: Option<&str>,
    ) -> Result<(), Error> {
        let meta = self.state.style_meta.entry(sign).or_default();
        match value.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => {
                meta.inline_prop_styles
                    .insert(prop.to_owned(), v.to_owned());
            }
            None => {
                meta.inline_prop_styles.remove(prop);
            }
        }
        self.reconcile_style_props(sign, [prop.to_owned()])
    }

    fn apply_style_attr_value(
        &mut self,
        sign: SignId,
        prop: &str,
        value: &AttributeValue,
    ) -> Result<(), Error> {
        match value {
            AttributeValue::Text(s) => self.apply_style_prop(sign, prop, Some(s.as_str())),
            AttributeValue::Float(f) => {
                let s = f.to_string();
                self.apply_style_prop(sign, prop, Some(&s))
            }
            AttributeValue::Int(i) => {
                let s = i.to_string();
                self.apply_style_prop(sign, prop, Some(&s))
            }
            AttributeValue::Bool(b) => {
                let s = b.to_string();
                self.apply_style_prop(sign, prop, Some(&s))
            }
            AttributeValue::None => self.apply_style_prop(sign, prop, None),
            AttributeValue::Listener(_) | AttributeValue::Any(_) => Err(Error::new(
                Status::Unsupported,
                format!("unsupported dynamic style value for `{prop}`"),
            )),
        }
    }

    fn update_selector_attr(
        &mut self,
        sign: SignId,
        name: &str,
        value: Option<&str>,
    ) -> Result<(), Error> {
        if self.state.stylesheet.is_empty() {
            return Ok(());
        }
        if name == "id" {
            if let Some(meta) = self.state.style_meta.get_mut(&sign) {
                meta.id = value.map(str::to_owned);
            }
            self.refresh_stylesheet_styles(sign)?;
        } else if name == "class" {
            if let Some(meta) = self.state.style_meta.get_mut(&sign) {
                meta.classes = value
                    .map(|s| s.split_whitespace().map(str::to_owned).collect())
                    .unwrap_or_default();
            }
            self.refresh_stylesheet_styles(sign)?;
        }
        Ok(())
    }

    fn apply_static_attr(&mut self, sign: SignId, name: &str, value: &str) -> Result<(), Error> {
        if name == "style" {
            return self.apply_inline_style_str(sign, Some(value));
        }
        self.ctx.set_attr(sign, name, value)?;
        self.update_selector_attr(sign, name, Some(value))
    }

    fn apply_attr_value(
        &mut self,
        sign: SignId,
        name: &str,
        value: &AttributeValue,
    ) -> Result<(), Error> {
        if name == "style" {
            let style_text = match value {
                AttributeValue::Text(s) => Some(s.as_str()),
                AttributeValue::None => None,
                _ => {
                    return Err(Error::new(
                        Status::InvalidArgument,
                        "style attribute must be a string or None",
                    ));
                }
            };
            return self.apply_inline_style_str(sign, style_text);
        }

        match value {
            AttributeValue::Text(s) => {
                self.ctx.set_attr(sign, name, s.as_str())?;
                self.update_selector_attr(sign, name, Some(s.as_str()))
            }
            AttributeValue::Float(f) => self.ctx.set_attr(sign, name, *f),
            AttributeValue::Int(i) => self.ctx.set_attr(sign, name, *i),
            AttributeValue::Bool(b) => self.ctx.set_attr(sign, name, *b),
            AttributeValue::None => {
                self.ctx.remove_attr(sign, name)?;
                self.update_selector_attr(sign, name, None)
            }
            AttributeValue::Listener(_) | AttributeValue::Any(_) => Err(Error::new(
                Status::Unsupported,
                format!("unsupported dynamic attribute value for `{name}`"),
            )),
        }
    }

    /// Parses CSS inline declarations (`"display: flex; color: #fff;"`) into `ctx.set_style`
    /// calls and cleanly restores removed properties to stylesheet / UA defaults or `reset_style`.
    fn apply_inline_style_str(&mut self, sign: SignId, style: Option<&str>) -> Result<(), Error> {
        let mut next_map: HashMap<String, String> = HashMap::new();
        if let Some(css) = style {
            for (prop, val) in parse_declarations(css) {
                next_map.insert(prop, val);
            }
        }

        let meta = self.state.style_meta.entry(sign).or_default();
        let mut affected: HashSet<String> = HashSet::new();
        for (k, old_v) in &meta.inline_attr_styles {
            if next_map.get(k) != Some(old_v) {
                affected.insert(k.clone());
            }
        }
        for (k, new_v) in &next_map {
            if meta.inline_attr_styles.get(k) != Some(new_v) {
                affected.insert(k.clone());
            }
        }
        meta.inline_attr_styles = next_map;
        self.reconcile_style_props(sign, affected)
    }

    /// Walks live descendants of `sign` via C++ SSOT (`first_child` / `next_sibling`) to clear
    /// local bookkeeping before calling `ctx.destroy_node(dom_sign)`.
    fn destroy_subtree(&mut self, sign: SignId) -> Result<(), Error> {
        let dom_sign = self.state.dom_sign(sign);
        let mut stack = vec![dom_sign];
        let mut visited = Vec::new();
        while let Some(curr) = stack.pop() {
            visited.push(curr);
            let mut child = self.ctx.first_child(curr)?;
            while let Some(c) = child {
                let next = self.ctx.next_sibling(c)?;
                stack.push(c);
                child = next;
            }
        }
        self.ctx.destroy_node(dom_sign)?;
        for dead in visited {
            self.state.forget_sign_bookkeeping(dead);
        }
        Ok(())
    }
}

impl WriteMutations for MutationWriter<'_> {
    fn append_children(&mut self, id: ElementId, m: usize) {
        self.run(|this| {
            let parent = this.node(id)?;
            for child in this.pop_nodes(m)? {
                this.append_prepared(parent, child)?;
            }
            Ok(())
        });
    }

    fn assign_node_id(&mut self, path: &'static [u8], id: ElementId) {
        self.run(|this| {
            let sign = this
                .state
                .stack
                .last()
                .and_then(|entry| entry.paths.get(path))
                .copied()
                .ok_or_else(|| {
                    Error::new(
                        Status::InvalidArgument,
                        format!("invalid Dioxus template path {path:?}"),
                    )
                })?;
            this.state.bind(id, sign);
            Ok(())
        });
    }

    fn create_placeholder(&mut self, id: ElementId) {
        self.run(|this| {
            let sign = this.create_placeholder_sign()?;
            this.state.bind(id, sign);
            this.state.stack.push(StackEntry {
                root: sign,
                paths: HashMap::from([(Vec::new(), sign)]),
            });
            Ok(())
        });
    }

    fn create_text_node(&mut self, value: &str, id: ElementId) {
        self.run(|this| {
            let sign = this.create_lynx_raw_text(value)?;
            this.state.bind(id, sign);
            this.state.stack.push(StackEntry {
                root: sign,
                paths: HashMap::from([(Vec::new(), sign)]),
            });
            Ok(())
        });
    }

    fn load_template(&mut self, template: Template, index: usize, id: ElementId) {
        self.run(|this| {
            let template_root = template.roots.get(index).ok_or_else(|| {
                Error::new(
                    Status::InvalidArgument,
                    format!("invalid Dioxus template root index {index}"),
                )
            })?;
            let mut paths = HashMap::new();
            let root = this.lower_template_node(template_root, &mut Vec::new(), &mut paths)?;
            this.state.bind(id, root);
            this.state.stack.push(StackEntry { root, paths });
            Ok(())
        });
    }

    fn replace_node_with(&mut self, id: ElementId, m: usize) {
        self.run(|this| {
            let replacements = this.pop_nodes(m)?;
            let old = this.node(id)?;
            for child in replacements {
                this.insert_before_prepared(old, child)?;
            }
            this.destroy_subtree(old)
        });
    }

    fn replace_placeholder_with_nodes(&mut self, path: &'static [u8], m: usize) {
        self.run(|this| {
            let replacements = this.pop_nodes(m)?;
            let placeholder = this
                .state
                .stack
                .last()
                .and_then(|entry| entry.paths.get(path))
                .copied()
                .ok_or_else(|| {
                    Error::new(
                        Status::InvalidArgument,
                        format!("invalid Dioxus placeholder path {path:?}"),
                    )
                })?;
            for child in replacements {
                this.insert_before_prepared(placeholder, child)?;
            }
            this.destroy_subtree(placeholder)
        });
    }

    fn insert_nodes_after(&mut self, id: ElementId, m: usize) {
        self.run(|this| {
            let mut anchor = this.node(id)?;
            for child in this.pop_nodes(m)? {
                anchor = this.insert_after_prepared(anchor, child)?;
            }
            Ok(())
        });
    }

    fn insert_nodes_before(&mut self, id: ElementId, m: usize) {
        self.run(|this| {
            let anchor = this.node(id)?;
            for child in this.pop_nodes(m)? {
                this.insert_before_prepared(anchor, child)?;
            }
            Ok(())
        });
    }

    fn set_attribute(
        &mut self,
        name: &'static str,
        ns: Option<&'static str>,
        value: &AttributeValue,
        id: ElementId,
    ) {
        self.run(|this| {
            let sign = this.node(id)?;
            match ns {
                Some("style") => this.apply_style_attr_value(sign, name, value),
                None => this.apply_attr_value(sign, name, value),
                Some(_) => Ok(()),
            }
        });
    }

    fn set_node_text(&mut self, value: &str, id: ElementId) {
        self.run(|this| {
            let sign = this.node(id)?;
            this.ctx.set_raw_text(sign, value)
        });
    }

    fn create_event_listener(&mut self, name: &'static str, id: ElementId) {
        self.run(|this| {
            if name == "mounted" || name == "onmounted" {
                this.state.pending_mounted.push(id);
                return Ok(());
            }
            let sign = this.node(id)?;
            // Replace existing listener if Dioxus re-registers the same `(id, name)`.
            if let Some(old_tag) = this.state.listeners_by_key.remove(&(id, name)) {
                if let Some(old) = this.state.listeners_by_tag.remove(&old_tag) {
                    let _ = this.ctx.remove_event_listener(old.listener);
                }
            }
            let lynx_name = map_event_to_lynx(name);
            let tag = this.state.alloc_tag();
            let listener =
                this.ctx
                    .add_event_listener(sign, lynx_name, ListenerFlags::BUBBLE, tag)?;
            this.state.listeners_by_key.insert((id, name), tag);
            this.state.listeners_by_tag.insert(
                tag,
                ListenerBinding {
                    element: id,
                    dioxus_name: name,
                    listener,
                },
            );
            Ok(())
        });
    }

    fn remove_event_listener(&mut self, name: &'static str, id: ElementId) {
        self.run(|this| {
            if let Some(tag) = this.state.listeners_by_key.remove(&(id, name)) {
                if let Some(binding) = this.state.listeners_by_tag.remove(&tag) {
                    this.ctx.remove_event_listener(binding.listener)?;
                }
            }
            Ok(())
        });
    }

    fn remove_node(&mut self, id: ElementId) {
        self.run(|this| {
            let sign = this.node(id)?;
            this.destroy_subtree(sign)
        });
    }

    fn push_root(&mut self, id: ElementId) {
        self.run(|this| {
            let root = this.node(id)?;
            this.state.stack.push(StackEntry {
                root,
                paths: HashMap::from([(Vec::new(), root)]),
            });
            Ok(())
        });
    }
}

#[allow(dead_code)]
fn _keep_value_import(_: Value<'_>) {}
