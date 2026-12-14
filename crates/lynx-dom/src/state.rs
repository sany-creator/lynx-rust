//! Consolidated per-renderer node bookkeeping.
//!
//! LynxEngine (C++) remains the single source of truth for tree topology and CSS. This module
//! only keeps the auxiliary Rust-side metadata needed to bridge declarative DSL mutations:
//! node id <-> `SignId`, inline style diffing history, UA defaults, raw-text wrapper relations,
//! listener routing, and pending synthetic `mounted` events.
//!
//! All per-node metadata lives in a single [`NodeState`] entry keyed by `SignId`, so forgetting
//! a node is an O(1) operation and cannot leave dangling bookkeeping in sibling containers.

use std::collections::HashMap;

use lynx_renderer::{ListenerId, SignId};

/// Framework-side node identifier (e.g. Dioxus `ElementId` / Yew node key).
pub type NodeKey = u64;

/// Routing record for one registered Lynx DOM event listener.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListenerBinding {
    pub key: NodeKey,
    pub event_name: &'static str,
    pub listener: ListenerId,
}

#[derive(Default)]
struct NodeState {
    /// Framework node key bound to this `SignId`, if the node is addressable by the DSL.
    key: Option<NodeKey>,
    /// Inline CSS property names written by the last `style="..."` update, used to reset
    /// removed properties.
    applied_styles: Vec<String>,
    /// UA default styles applied at creation time, restored when a user override is reset.
    ua_styles: &'static [(&'static str, &'static str)],
    /// True for Lynx `<text>` elements that may directly host `raw-text` children.
    text_container: bool,
    /// True for nodes created via `create_raw_text`.
    raw_text: bool,
    /// For a bare `raw-text` node, the auto-created `<text>` wrapper currently hosting it.
    text_wrapper: Option<SignId>,
    /// `(node key, tag, event_name)` listener records owned by this node, for O(1) cleanup.
    listener_tags: Vec<(NodeKey, u64, &'static str)>,
}

/// Framework-agnostic bridge state for one mounted renderer.
pub struct DomBridge {
    /// DSL node key -> Lynx `SignId`.
    nodes: HashMap<NodeKey, SignId>,
    /// Consolidated metadata per live `SignId`.
    states: HashMap<SignId, NodeState>,
    /// `(node key, framework event name) -> event tag`.
    listeners_by_key: HashMap<(NodeKey, &'static str), u64>,
    /// `event tag -> routing binding`.
    listeners_by_tag: HashMap<u64, ListenerBinding>,
    /// Node keys that registered `mounted` and need a synthetic event after commit.
    pending_mounted: Vec<NodeKey>,
    next_tag: u64,
}

impl DomBridge {
    /// Creates a bridge and binds the framework root key `0` to `root`.
    pub fn new(root: SignId) -> Self {
        let mut bridge = Self {
            nodes: HashMap::new(),
            states: HashMap::new(),
            listeners_by_key: HashMap::new(),
            listeners_by_tag: HashMap::new(),
            pending_mounted: Vec::new(),
            next_tag: 1,
        };
        bridge.bind(0, root);
        bridge
    }

    /// Returns the live Lynx sign mapped to a framework node key, if any.
    pub fn sign_for(&self, key: NodeKey) -> Option<SignId> {
        self.nodes.get(&key).copied()
    }

    /// Binds a framework node key to a Lynx sign, replacing any previous mapping.
    pub fn bind(&mut self, key: NodeKey, sign: SignId) {
        if let Some(old_sign) = self.nodes.insert(key, sign)
            && old_sign != sign
            && let Some(old_state) = self.states.get_mut(&old_sign)
            && old_state.key == Some(key)
        {
            old_state.key = None;
        }
        let state = self.states.entry(sign).or_default();
        if let Some(previous_key) = state.key.replace(key)
            && previous_key != key
            && self.nodes.get(&previous_key) == Some(&sign)
        {
            self.nodes.remove(&previous_key);
        }
    }

    /// Forgets all Rust-side metadata for a destroyed Lynx subtree node.
    pub fn forget_sign(&mut self, sign: SignId) {
        let Some(state) = self.states.remove(&sign) else {
            return;
        };
        let key = state.key;
        if let Some(key) = key
            && self.nodes.get(&key) == Some(&sign)
        {
            self.nodes.remove(&key);
        }
        for (listener_key, tag, event_name) in state.listener_tags {
            self.listeners_by_tag.remove(&tag);
            self.listeners_by_key.remove(&(listener_key, event_name));
        }
    }

    /// Marks `sign` as a Lynx `<text>` element that may directly host raw text.
    pub fn mark_text_container(&mut self, sign: SignId) {
        self.states.entry(sign).or_default().text_container = true;
    }

    /// Marks `sign` as a `raw-text` node created via `Context::create_raw_text`.
    pub fn mark_raw_text(&mut self, sign: SignId) {
        self.states.entry(sign).or_default().raw_text = true;
    }

    /// Records the UA default styles applied to `sign`.
    pub fn set_ua_styles(&mut self, sign: SignId, styles: &'static [(&'static str, &'static str)]) {
        self.states.entry(sign).or_default().ua_styles = styles;
    }

    /// Returns the UA default value for `prop` on `sign`, if one was applied.
    pub fn ua_default_style(&self, sign: SignId, prop: &str) -> Option<&'static str> {
        self.states
            .get(&sign)
            .and_then(|state| state.ua_styles.iter().find(|(p, _)| *p == prop))
            .map(|(_, value)| *value)
    }

    /// Replaces the recorded inline-style property set for `sign`.
    pub fn set_applied_styles(&mut self, sign: SignId, props: Vec<String>) {
        let state = self.states.entry(sign).or_default();
        state.applied_styles = props;
    }

    /// Returns the inline-style property names previously applied to `sign`.
    pub fn applied_styles(&self, sign: SignId) -> &[String] {
        self.states
            .get(&sign)
            .map(|state| state.applied_styles.as_slice())
            .unwrap_or(&[])
    }

    /// Returns true if `sign` is a raw-text node.
    pub fn is_raw_text(&self, sign: SignId) -> bool {
        self.states.get(&sign).is_some_and(|state| state.raw_text)
    }

    /// Returns true if `sign` is a `<text>` container.
    pub fn is_text_container(&self, sign: SignId) -> bool {
        self.states
            .get(&sign)
            .is_some_and(|state| state.text_container)
    }

    /// Returns the `<text>` wrapper hosting a bare raw-text node, if one was created.
    pub fn text_wrapper(&self, sign: SignId) -> Option<SignId> {
        self.states.get(&sign).and_then(|state| state.text_wrapper)
    }

    /// Records that `wrapper` (a newly created `<text>` element) hosts raw-text node `child`.
    pub fn register_text_wrapper(&mut self, child: SignId, wrapper: SignId) {
        self.mark_text_container(wrapper);
        self.states.entry(child).or_default().text_wrapper = Some(wrapper);
    }

    /// Returns the sign occupying `sign`'s slot in its parent's Lynx tree (the auto-created
    /// `<text>` wrapper for a wrapped raw-text node, otherwise `sign` itself).
    pub fn dom_sign(&self, sign: SignId) -> SignId {
        self.text_wrapper(sign).unwrap_or(sign)
    }

    /// Allocates a nonzero unique listener tag.
    pub fn alloc_tag(&mut self) -> u64 {
        let tag = self.next_tag;
        self.next_tag = self.next_tag.wrapping_add(1).max(1);
        tag
    }

    /// Removes and returns any existing listener for `(key, event_name)`.
    ///
    /// The caller is responsible for calling `remove_event_listener` on the returned id.
    pub fn take_listener(&mut self, key: NodeKey, event_name: &'static str) -> Option<ListenerId> {
        let tag = self.listeners_by_key.remove(&(key, event_name))?;
        let binding = self.listeners_by_tag.remove(&tag)?;
        if let Some(sign) = self.sign_for(key)
            && let Some(state) = self.states.get_mut(&sign)
        {
            state.listener_tags.retain(|(_, t, _)| *t != tag);
        }
        Some(binding.listener)
    }

    /// Records a newly registered listener for `(key, event_name)` with `tag` and `listener`.
    pub fn register_listener(
        &mut self,
        key: NodeKey,
        event_name: &'static str,
        tag: u64,
        listener: ListenerId,
    ) {
        self.listeners_by_key.insert((key, event_name), tag);
        self.listeners_by_tag.insert(
            tag,
            ListenerBinding {
                key,
                event_name,
                listener,
            },
        );
        if let Some(sign) = self.sign_for(key)
            && let Some(state) = self.states.get_mut(&sign)
        {
            state.listener_tags.push((key, tag, event_name));
        }
    }

    /// Returns the listener routing binding for an event tag, if still live.
    pub fn resolve_tag(&self, tag: u64) -> Option<ListenerBinding> {
        self.listeners_by_tag.get(&tag).copied()
    }

    /// Queues a framework node key for a synthetic `mounted` event after the next commit.
    pub fn queue_mounted(&mut self, key: NodeKey) {
        self.pending_mounted.push(key);
    }

    /// Takes all pending `mounted` keys.
    pub fn take_pending_mounted(&mut self) -> Vec<NodeKey> {
        std::mem::take(&mut self.pending_mounted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(raw: i32) -> SignId {
        SignId::new(raw).expect("valid sign")
    }

    fn listener(raw: u32) -> ListenerId {
        ListenerId::new(raw).expect("valid listener")
    }

    #[test]
    fn forgetting_node_clears_all_consolidated_bookkeeping() {
        let mut bridge = DomBridge::new(sign(0));
        let node = sign(7);
        bridge.bind(42, node);
        bridge.mark_raw_text(node);
        bridge.set_ua_styles(node, &[("font-weight", "bold")]);
        bridge.set_applied_styles(node, vec!["color".to_owned()]);
        let tag = bridge.alloc_tag();
        bridge.register_listener(42, "tap", tag, listener(1));

        assert_eq!(bridge.sign_for(42), Some(node));
        assert_eq!(bridge.resolve_tag(tag).map(|b| b.key), Some(42));
        assert_eq!(bridge.ua_default_style(node, "font-weight"), Some("bold"));
        assert_eq!(bridge.applied_styles(node), ["color"]);

        bridge.forget_sign(node);

        assert_eq!(bridge.sign_for(42), None);
        assert!(bridge.resolve_tag(tag).is_none());
        assert!(bridge.applied_styles(node).is_empty());
        assert!(bridge.ua_default_style(node, "font-weight").is_none());
        assert!(!bridge.is_raw_text(node));
        assert!(bridge.listeners_by_key.is_empty());
        assert!(bridge.listeners_by_tag.is_empty());
        assert_eq!(bridge.states.len(), 1, "only the root state remains");
        assert_eq!(bridge.nodes.len(), 1, "only the root mapping remains");
    }

    #[test]
    fn listener_replacement_and_removal_keep_maps_in_sync() {
        let mut bridge = DomBridge::new(sign(0));
        let node = sign(3);
        bridge.bind(9, node);

        let first = bridge.alloc_tag();
        bridge.register_listener(9, "tap", first, listener(11));
        assert_eq!(bridge.take_listener(9, "tap"), Some(listener(11)));
        assert!(bridge.resolve_tag(first).is_none());

        let second = bridge.alloc_tag();
        bridge.register_listener(9, "tap", second, listener(12));
        assert_eq!(bridge.take_listener(9, "tap"), Some(listener(12)));
        assert!(bridge.listeners_by_key.is_empty());
        assert!(bridge.listeners_by_tag.is_empty());
        assert!(bridge.states.get(&node).unwrap().listener_tags.is_empty());
    }

    #[test]
    fn text_wrapper_relations_round_trip() {
        let mut bridge = DomBridge::new(sign(0));
        let raw = sign(5);
        let wrapper = sign(6);
        bridge.mark_raw_text(raw);
        bridge.register_text_wrapper(raw, wrapper);
        assert!(bridge.is_raw_text(raw));
        assert!(bridge.is_text_container(wrapper));
        assert_eq!(bridge.dom_sign(raw), wrapper);
        assert_eq!(bridge.dom_sign(wrapper), wrapper);
    }

    #[test]
    fn rebinding_node_key_still_cleans_old_listeners_on_forget() {
        let mut bridge = DomBridge::new(sign(0));
        let old = sign(10);
        let new = sign(11);
        bridge.bind(4, old);
        let tag = bridge.alloc_tag();
        bridge.register_listener(4, "tap", tag, listener(1));
        bridge.bind(4, new);
        bridge.forget_sign(old);
        assert!(bridge.resolve_tag(tag).is_none());
        assert!(bridge.listeners_by_key.is_empty());
    }

    #[test]
    fn pending_mounted_and_rebind() {
        let mut bridge = DomBridge::new(sign(0));
        bridge.queue_mounted(1);
        bridge.queue_mounted(2);
        assert_eq!(bridge.take_pending_mounted(), vec![1, 2]);
        assert!(bridge.take_pending_mounted().is_empty());

        let old = sign(10);
        let new = sign(11);
        bridge.bind(4, old);
        bridge.bind(4, new);
        assert_eq!(bridge.sign_for(4), Some(new));
        bridge.forget_sign(old);
        assert_eq!(bridge.sign_for(4), Some(new));
    }
}
