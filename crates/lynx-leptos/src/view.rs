//! Fine-grained view traits, type erasure (`AnyView`), and control-flow combinators
//! (`show`, `show_when`, `for_each`, `keyed`).

use std::any::Any;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use either_of::{Either, EitherOf3, EitherOf4};
use lynx_dom::NodeKey;
use reactive_graph::computed::{ArcMemo, Memo};
use reactive_graph::effect::RenderEffect;
use reactive_graph::owner::Owner;
use reactive_graph::signal::{ArcReadSignal, ArcRwSignal, ReadSignal, RwSignal};
use reactive_graph::traits::Get;

use crate::runtime::Runtime;

/// Where a newly mounted view should attach its top-level Lynx nodes.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum InsertPos {
    Append(NodeKey),
    Before(NodeKey),
}

/// Retained runtime state for a mounted view.
pub trait ViewState: 'static {
    /// Moves all live top-level Lynx nodes owned by this view to immediately before `anchor`.
    fn move_before(&self, rt: &Runtime, anchor: NodeKey);

    /// Unmounts and destroys all live Lynx nodes and reactive effects owned by this view.
    fn unmount(self, rt: &Runtime);
}

/// Core view trait implemented by elements, text, primitives, tuples, signals, reactive closures,
/// `Option`, `Either`, `Vec`, `AnyView`, and control-flow combinators.
///
/// Unlike Leptos 0.7's shelved generic renderer, `IntoView` binds directly to the single concrete
/// `lynx-renderer` runtime, avoiding `<R: Renderer>` monomorphization across the view tree.
pub trait IntoView: Sized + 'static {
    type State: ViewState;

    #[doc(hidden)]
    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State;

    #[doc(hidden)]
    fn update(self, rt: &Runtime, state: &mut Self::State);
}

// ---------------------------------------------------------------------------
// Empty view `()`
// ---------------------------------------------------------------------------

impl ViewState for () {
    fn move_before(&self, _rt: &Runtime, _anchor: NodeKey) {}
    fn unmount(self, _rt: &Runtime) {}
}

impl IntoView for () {
    type State = ();

    fn mount(self, _rt: &Runtime, _pos: InsertPos) -> Self::State {}

    fn update(self, _rt: &Runtime, _state: &mut Self::State) {}
}

// ---------------------------------------------------------------------------
// Text & primitive display views (in-place `set_raw_text` updates)
// ---------------------------------------------------------------------------

pub struct TextState {
    key: NodeKey,
    last: String,
}

impl ViewState for TextState {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        rt.insert_before(anchor, self.key);
    }

    fn unmount(self, rt: &Runtime) {
        rt.destroy_subtree(self.key);
    }
}

fn mount_text(rt: &Runtime, pos: InsertPos, text: String) -> TextState {
    let key = rt.create_text(text.clone());
    rt.attach(pos, key);
    TextState { key, last: text }
}

fn update_text(rt: &Runtime, state: &mut TextState, text: String) {
    if state.last != text {
        rt.set_text(state.key, text.clone());
        state.last = text;
    }
}

impl IntoView for &'static str {
    type State = TextState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        mount_text(rt, pos, self.to_owned())
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        if state.last != self {
            rt.set_text(state.key, self.to_owned());
            state.last.clear();
            state.last.push_str(self);
        }
    }
}

impl IntoView for String {
    type State = TextState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        mount_text(rt, pos, self)
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        update_text(rt, state, self);
    }
}

impl IntoView for Cow<'static, str> {
    type State = TextState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        mount_text(rt, pos, self.into_owned())
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        update_text(rt, state, self.into_owned());
    }
}

macro_rules! impl_display_into_view {
    ($($ty:ty),* $(,)?) => {
        $(
            impl IntoView for $ty {
                type State = TextState;

                fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
                    mount_text(rt, pos, self.to_string())
                }

                fn update(self, rt: &Runtime, state: &mut Self::State) {
                    update_text(rt, state, self.to_string());
                }
            }
        )*
    };
}

impl_display_into_view!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64, char, bool,
);

// ---------------------------------------------------------------------------
// Type-erased `AnyView` and `IntoAny`
// ---------------------------------------------------------------------------

pub(crate) trait ErasedViewState: 'static {
    fn move_before_erased(&self, rt: &Runtime, anchor: NodeKey);
    fn unmount_erased(self: Box<Self>, rt: &Runtime);
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<S: ViewState> ErasedViewState for S {
    fn move_before_erased(&self, rt: &Runtime, anchor: NodeKey) {
        self.move_before(rt, anchor);
    }

    fn unmount_erased(self: Box<Self>, rt: &Runtime) {
        (*self).unmount(rt);
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

type AnyMountFn = Box<dyn FnOnce(&Runtime, InsertPos) -> Box<dyn ErasedViewState>>;
type AnyUpdateFn = Box<dyn FnOnce(&Runtime, &mut AnyViewState)>;

/// Type-erased view allowing heterogeneous branches (e.g. `match`) and child lists without
/// propagating complex generic types.
pub struct AnyView {
    mount_fn: AnyMountFn,
    update_fn: AnyUpdateFn,
}

/// Retained state for a mounted [`AnyView`].
pub struct AnyViewState {
    anchor: NodeKey,
    parent_owner: Owner,
    child_owner: Owner,
    inner: Option<Box<dyn ErasedViewState>>,
}

impl ViewState for AnyViewState {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        if let Some(inner) = &self.inner {
            inner.move_before_erased(rt, anchor);
        }
        rt.insert_before(anchor, self.anchor);
    }

    fn unmount(self, rt: &Runtime) {
        self.child_owner.cleanup();
        if let Some(inner) = self.inner {
            inner.unmount_erased(rt);
        }
        rt.destroy_subtree(self.anchor);
    }
}

impl IntoView for AnyView {
    type State = AnyViewState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let anchor = rt.create_placeholder();
        rt.attach(pos, anchor);
        let parent_owner = Owner::current().unwrap_or_default();
        let child_owner = parent_owner.child();
        let inner = child_owner.with(|| (self.mount_fn)(rt, InsertPos::Before(anchor)));
        AnyViewState {
            anchor,
            parent_owner,
            child_owner,
            inner: Some(inner),
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        (self.update_fn)(rt, state);
    }
}

/// Converts any [`IntoView`] into a type-erased [`AnyView`], matching Leptos 0.8's `.into_any()`.
pub trait IntoAny: IntoView {
    fn into_any(self) -> AnyView {
        let slot = Rc::new(RefCell::new(Some(self)));
        let mount_slot = Rc::clone(&slot);
        let update_slot = slot;
        AnyView {
            mount_fn: Box::new(move |rt, pos| {
                let view = mount_slot
                    .borrow_mut()
                    .take()
                    .expect("AnyView mounted once");
                Box::new(view.mount(rt, pos))
            }),
            update_fn: Box::new(move |rt, state| {
                let view = update_slot
                    .borrow_mut()
                    .take()
                    .expect("AnyView updated once");
                // Fast path: same concrete `Self::State` type -> update in place.
                if let Some(inner) = state.inner.as_mut()
                    && let Some(typed) = inner.as_any_mut().downcast_mut::<Self::State>()
                {
                    state.child_owner.with(|| view.update(rt, typed));
                    return;
                }
                // Branch changed type -> tear down old child owner & nodes, mount fresh.
                state.child_owner.cleanup();
                if let Some(old) = state.inner.take() {
                    old.unmount_erased(rt);
                }
                let next_owner = state.parent_owner.child();
                let next_inner =
                    next_owner.with(|| Box::new(view.mount(rt, InsertPos::Before(state.anchor))));
                state.child_owner = next_owner;
                state.inner = Some(next_inner);
            }),
        }
    }
}

impl<V: IntoView> IntoAny for V {}

// ---------------------------------------------------------------------------
// `Option<V>` conditional view
// ---------------------------------------------------------------------------

pub struct OptionState<S: ViewState> {
    anchor: NodeKey,
    parent_owner: Owner,
    branch: Option<(Owner, S)>,
}

impl<S: ViewState> ViewState for OptionState<S> {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        if let Some((_, state)) = &self.branch {
            state.move_before(rt, anchor);
        }
        rt.insert_before(anchor, self.anchor);
    }

    fn unmount(self, rt: &Runtime) {
        if let Some((owner, state)) = self.branch {
            owner.cleanup();
            state.unmount(rt);
        }
        rt.destroy_subtree(self.anchor);
    }
}

impl<V: IntoView> IntoView for Option<V> {
    type State = OptionState<V::State>;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let anchor = rt.create_placeholder();
        rt.attach(pos, anchor);
        let parent_owner = Owner::current().unwrap_or_default();
        let branch = self.map(|v| {
            let child_owner = parent_owner.child();
            let state = child_owner.with(|| v.mount(rt, InsertPos::Before(anchor)));
            (child_owner, state)
        });
        OptionState {
            anchor,
            parent_owner,
            branch,
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        match (self, &mut state.branch) {
            (Some(v), Some((owner, existing))) => {
                owner.with(|| v.update(rt, existing));
            }
            (Some(v), None) => {
                let child_owner = state.parent_owner.child();
                let mounted = child_owner.with(|| v.mount(rt, InsertPos::Before(state.anchor)));
                state.branch = Some((child_owner, mounted));
            }
            (None, slot @ Some(_)) => {
                if let Some((owner, old)) = slot.take() {
                    owner.cleanup();
                    old.unmount(rt);
                }
            }
            (None, None) => {}
        }
    }
}

// ---------------------------------------------------------------------------
// `Either<A, B>` / `EitherOf3` / `EitherOf4`
// ---------------------------------------------------------------------------

enum EitherBranch<A, B> {
    Left(Owner, A),
    Right(Owner, B),
}

pub struct EitherState<A: ViewState, B: ViewState> {
    anchor: NodeKey,
    parent_owner: Owner,
    branch: Option<EitherBranch<A, B>>,
}

impl<A: ViewState, B: ViewState> ViewState for EitherState<A, B> {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        match &self.branch {
            Some(EitherBranch::Left(_, a)) => a.move_before(rt, anchor),
            Some(EitherBranch::Right(_, b)) => b.move_before(rt, anchor),
            None => {}
        }
        rt.insert_before(anchor, self.anchor);
    }

    fn unmount(self, rt: &Runtime) {
        match self.branch {
            Some(EitherBranch::Left(owner, a)) => {
                owner.cleanup();
                a.unmount(rt);
            }
            Some(EitherBranch::Right(owner, b)) => {
                owner.cleanup();
                b.unmount(rt);
            }
            None => {}
        }
        rt.destroy_subtree(self.anchor);
    }
}

impl<A: IntoView, B: IntoView> IntoView for Either<A, B> {
    type State = EitherState<A::State, B::State>;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let anchor = rt.create_placeholder();
        rt.attach(pos, anchor);
        let parent_owner = Owner::current().unwrap_or_default();
        let child_owner = parent_owner.child();
        let branch = match self {
            Either::Left(a) => {
                let s = child_owner.with(|| a.mount(rt, InsertPos::Before(anchor)));
                EitherBranch::Left(child_owner, s)
            }
            Either::Right(b) => {
                let s = child_owner.with(|| b.mount(rt, InsertPos::Before(anchor)));
                EitherBranch::Right(child_owner, s)
            }
        };
        EitherState {
            anchor,
            parent_owner,
            branch: Some(branch),
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        match (self, &mut state.branch) {
            (Either::Left(a), Some(EitherBranch::Left(owner, existing))) => {
                owner.with(|| a.update(rt, existing));
            }
            (Either::Right(b), Some(EitherBranch::Right(owner, existing))) => {
                owner.with(|| b.update(rt, existing));
            }
            (next, slot) => {
                if let Some(old) = slot.take() {
                    match old {
                        EitherBranch::Left(owner, a) => {
                            owner.cleanup();
                            a.unmount(rt);
                        }
                        EitherBranch::Right(owner, b) => {
                            owner.cleanup();
                            b.unmount(rt);
                        }
                    }
                }
                let child_owner = state.parent_owner.child();
                let mounted = match next {
                    Either::Left(a) => {
                        let s = child_owner.with(|| a.mount(rt, InsertPos::Before(state.anchor)));
                        EitherBranch::Left(child_owner, s)
                    }
                    Either::Right(b) => {
                        let s = child_owner.with(|| b.mount(rt, InsertPos::Before(state.anchor)));
                        EitherBranch::Right(child_owner, s)
                    }
                };
                *slot = Some(mounted);
            }
        }
    }
}

impl<A: IntoView, B: IntoView, C: IntoView> IntoView for EitherOf3<A, B, C> {
    type State = AnyViewState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        match self {
            EitherOf3::A(v) => v.into_any().mount(rt, pos),
            EitherOf3::B(v) => v.into_any().mount(rt, pos),
            EitherOf3::C(v) => v.into_any().mount(rt, pos),
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        match self {
            EitherOf3::A(v) => v.into_any().update(rt, state),
            EitherOf3::B(v) => v.into_any().update(rt, state),
            EitherOf3::C(v) => v.into_any().update(rt, state),
        }
    }
}

impl<A: IntoView, B: IntoView, C: IntoView, D: IntoView> IntoView for EitherOf4<A, B, C, D> {
    type State = AnyViewState;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        match self {
            EitherOf4::A(v) => v.into_any().mount(rt, pos),
            EitherOf4::B(v) => v.into_any().mount(rt, pos),
            EitherOf4::C(v) => v.into_any().mount(rt, pos),
            EitherOf4::D(v) => v.into_any().mount(rt, pos),
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        match self {
            EitherOf4::A(v) => v.into_any().update(rt, state),
            EitherOf4::B(v) => v.into_any().update(rt, state),
            EitherOf4::C(v) => v.into_any().update(rt, state),
            EitherOf4::D(v) => v.into_any().update(rt, state),
        }
    }
}

// ---------------------------------------------------------------------------
// `Vec<V>` (unkeyed list)
// ---------------------------------------------------------------------------

pub struct VecState<S: ViewState> {
    anchor: NodeKey,
    parent_owner: Owner,
    items: Vec<(Owner, S)>,
}

impl<S: ViewState> ViewState for VecState<S> {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        for (_, item) in &self.items {
            item.move_before(rt, anchor);
        }
        rt.insert_before(anchor, self.anchor);
    }

    fn unmount(self, rt: &Runtime) {
        for (owner, item) in self.items {
            owner.cleanup();
            item.unmount(rt);
        }
        rt.destroy_subtree(self.anchor);
    }
}

impl<V: IntoView> IntoView for Vec<V> {
    type State = VecState<V::State>;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let anchor = rt.create_placeholder();
        rt.attach(pos, anchor);
        let parent_owner = Owner::current().unwrap_or_default();
        let items = self
            .into_iter()
            .map(|v| {
                let owner = parent_owner.child();
                let s = owner.with(|| v.mount(rt, InsertPos::Before(anchor)));
                (owner, s)
            })
            .collect();
        VecState {
            anchor,
            parent_owner,
            items,
        }
    }

    fn update(self, rt: &Runtime, state: &mut Self::State) {
        let mut iter = self.into_iter();
        let mut idx = 0;
        while idx < state.items.len() {
            if let Some(next_v) = iter.next() {
                let (owner, existing) = &mut state.items[idx];
                owner.with(|| next_v.update(rt, existing));
                idx += 1;
            } else {
                break;
            }
        }
        if idx < state.items.len() {
            for (owner, old) in state.items.drain(idx..) {
                owner.cleanup();
                old.unmount(rt);
            }
        }
        for v in iter {
            let owner = state.parent_owner.child();
            let s = owner.with(|| v.mount(rt, InsertPos::Before(state.anchor)));
            state.items.push((owner, s));
        }
    }
}

// ---------------------------------------------------------------------------
// Tuples `(A,)`, `(A, B)`, ..., up to 12 children (exact Leptos `.child((a, b, c))`)
// ---------------------------------------------------------------------------

macro_rules! impl_tuple_views {
    ($($name:ident : $idx:tt),+ $(,)?) => {
        impl<$($name: ViewState),+> ViewState for ($($name,)+) {
            fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
                $(self.$idx.move_before(rt, anchor);)+
            }

            fn unmount(self, rt: &Runtime) {
                $(self.$idx.unmount(rt);)+
            }
        }

        impl<$($name: IntoView),+> IntoView for ($($name,)+) {
            type State = ($($name::State,)+);

            fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
                ($(self.$idx.mount(rt, pos),)+)
            }

            fn update(self, rt: &Runtime, state: &mut Self::State) {
                $(self.$idx.update(rt, &mut state.$idx);)+
            }
        }
    };
}

impl_tuple_views!(A: 0);
impl_tuple_views!(A: 0, B: 1);
impl_tuple_views!(A: 0, B: 1, C: 2);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8, J: 9);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8, J: 9, K: 10);
impl_tuple_views!(A: 0, B: 1, C: 2, D: 3, E: 4, F: 5, G: 6, H: 7, I: 8, J: 9, K: 10, L: 11);

// ---------------------------------------------------------------------------
// Reactive closures `FnMut() -> V` and Signals (`ReadSignal`, `RwSignal`, `Memo`, ...)
// ---------------------------------------------------------------------------

pub struct ReactiveState<S: ViewState> {
    effect: Option<RenderEffect<()>>,
    inner: Rc<RefCell<Option<S>>>,
}

impl<S: ViewState> ViewState for ReactiveState<S> {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        if let Some(state) = self.inner.borrow().as_ref() {
            state.move_before(rt, anchor);
        }
    }

    fn unmount(mut self, rt: &Runtime) {
        // Cancel the RenderEffect before tearing down its mounted view state.
        self.effect.take();
        if let Some(state) = self.inner.borrow_mut().take() {
            state.unmount(rt);
        }
    }
}

impl<F, V> IntoView for F
where
    F: FnMut() -> V + 'static,
    V: IntoView,
{
    type State = ReactiveState<V::State>;

    fn mount(mut self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let rt_clone = rt.clone();
        let inner: Rc<RefCell<Option<V::State>>> = Rc::new(RefCell::new(None));
        let inner_cb = Rc::clone(&inner);
        let parent_owner = Owner::current().unwrap_or_default();

        let effect = RenderEffect::new(move |_| {
            let value = self();
            let mut slot = inner_cb.borrow_mut();
            match slot.as_mut() {
                Some(existing) => {
                    parent_owner.with(|| value.update(&rt_clone, existing));
                }
                None => {
                    let mounted = parent_owner.with(|| value.mount(&rt_clone, pos));
                    *slot = Some(mounted);
                }
            }
        });

        ReactiveState {
            effect: Some(effect),
            inner,
        }
    }

    fn update(self, _rt: &Runtime, _state: &mut Self::State) {
        // Reactive closures drive their own updates via their `RenderEffect`.
    }
}

macro_rules! impl_signal_into_view {
    ($($sig:ident),* $(,)?) => {
        $(
            impl<T> IntoView for $sig<T>
            where
                T: IntoView + Clone + Send + Sync + 'static,
            {
                type State = ReactiveState<T::State>;

                fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
                    (move || self.get()).mount(rt, pos)
                }

                fn update(self, _rt: &Runtime, _state: &mut Self::State) {}
            }
        )*
    };
}

impl_signal_into_view!(
    ReadSignal,
    RwSignal,
    Memo,
    ArcReadSignal,
    ArcRwSignal,
    ArcMemo,
);

// ---------------------------------------------------------------------------
// Control flow: `show`, `show_when`, `for_each`, `keyed`
// ---------------------------------------------------------------------------

/// Memoized conditional view matching Leptos `<Show>`: only tears down and rebuilds its branch
/// when `when()` flips between `true` and `false`.
pub fn show<W, C, F, V1, V2>(when: W, children: C, fallback: F) -> impl IntoView
where
    W: Fn() -> bool + Send + Sync + 'static,
    C: Fn() -> V1 + 'static,
    F: Fn() -> V2 + 'static,
    V1: IntoView,
    V2: IntoView,
{
    let memoized = ArcMemo::new(move |_| when());
    move || {
        if memoized.get() {
            Either::Left(children())
        } else {
            Either::Right(fallback())
        }
    }
}

/// Shorthand for [`show`] with an empty fallback (`()`).
pub fn show_when<W, C, V>(when: W, children: C) -> impl IntoView
where
    W: Fn() -> bool + Send + Sync + 'static,
    C: Fn() -> V + 'static,
    V: IntoView,
{
    show(when, children, || ())
}

struct KeyedRow<K, S: ViewState> {
    key: K,
    owner: Owner,
    state: S,
}

struct KeyedListInner<K, S: ViewState> {
    anchor: NodeKey,
    rows: Vec<KeyedRow<K, S>>,
}

pub struct KeyedListState<K: 'static, S: ViewState> {
    effect: Option<RenderEffect<()>>,
    inner: Rc<RefCell<KeyedListInner<K, S>>>,
}

impl<K: 'static, S: ViewState> ViewState for KeyedListState<K, S> {
    fn move_before(&self, rt: &Runtime, anchor: NodeKey) {
        let inner = self.inner.borrow();
        for row in &inner.rows {
            row.state.move_before(rt, anchor);
        }
        rt.insert_before(anchor, inner.anchor);
    }

    fn unmount(mut self, rt: &Runtime) {
        self.effect.take();
        let mut inner = self.inner.borrow_mut();
        for row in inner.rows.drain(..) {
            row.owner.cleanup();
            row.state.unmount(rt);
        }
        rt.destroy_subtree(inner.anchor);
    }
}

type KeyedMarker<I, T, K, V> = std::marker::PhantomData<fn() -> (I, T, K, V)>;

/// Keyed list view preserving each item's `Owner`, `SignId`s, and event listeners across
/// insertions, deletions, filters, and reorders (matching Leptos `<For>`).
pub struct KeyedList<IF, I, T, KF, K, CF, V> {
    each: IF,
    key: KF,
    children: CF,
    _marker: KeyedMarker<I, T, K, V>,
}

impl<IF, I, T, KF, K, CF, V> IntoView for KeyedList<IF, I, T, KF, K, CF, V>
where
    IF: Fn() -> I + 'static,
    I: IntoIterator<Item = T> + 'static,
    T: 'static,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    CF: Fn(T) -> V + 'static,
    V: IntoView,
{
    type State = KeyedListState<K, V::State>;

    fn mount(self, rt: &Runtime, pos: InsertPos) -> Self::State {
        let anchor = rt.create_placeholder();
        rt.attach(pos, anchor);

        let parent_owner = Owner::current().unwrap_or_default();
        let inner = Rc::new(RefCell::new(KeyedListInner {
            anchor,
            rows: Vec::new(),
        }));
        let inner_cb = Rc::clone(&inner);
        let rt_clone = rt.clone();
        let each = self.each;
        let key_fn = self.key;
        let children = self.children;

        let effect = RenderEffect::new(move |_| {
            let items: Vec<T> = each().into_iter().collect();
            let mut inner = inner_cb.borrow_mut();
            let prev_rows = std::mem::take(&mut inner.rows);

            let mut existing: HashMap<K, (usize, Owner, V::State)> =
                HashMap::with_capacity(prev_rows.len());
            for (old_idx, row) in prev_rows.into_iter().enumerate() {
                existing.insert(row.key, (old_idx, row.owner, row.state));
            }

            let mut next_rows: Vec<KeyedRow<K, V::State>> = Vec::with_capacity(items.len());
            let mut needs_reorder = false;
            let mut last_reused_idx: Option<usize> = None;
            let mut saw_new_row = false;

            for item in items {
                let k = key_fn(&item);
                if let Some((old_idx, owner, state)) = existing.remove(&k) {
                    if saw_new_row || last_reused_idx.is_some_and(|prev| old_idx < prev) {
                        needs_reorder = true;
                    }
                    last_reused_idx = Some(old_idx);
                    next_rows.push(KeyedRow {
                        key: k,
                        owner,
                        state,
                    });
                } else {
                    saw_new_row = true;
                    let owner = parent_owner.child();
                    let state =
                        owner.with(|| children(item).mount(&rt_clone, InsertPos::Before(anchor)));
                    next_rows.push(KeyedRow {
                        key: k,
                        owner,
                        state,
                    });
                }
            }

            // Tear down any keys removed from the list.
            for (_, (_, owner, state)) in existing {
                owner.cleanup();
                state.unmount(&rt_clone);
            }

            if needs_reorder {
                for row in &next_rows {
                    row.state.move_before(&rt_clone, anchor);
                }
            }

            inner.rows = next_rows;
        });

        KeyedListState {
            effect: Some(effect),
            inner,
        }
    }

    fn update(self, _rt: &Runtime, _state: &mut Self::State) {}
}

/// Keyed list combinator matching Leptos `<For>`: preserves each item's reactive [`Owner`],
/// Lynx `SignId`s, and event listeners across insertions, deletions, filters, and reorders.
pub fn for_each<IF, I, T, KF, K, CF, V>(
    each: IF,
    key: KF,
    children: CF,
) -> KeyedList<IF, I, T, KF, K, CF, V>
where
    IF: Fn() -> I + 'static,
    I: IntoIterator<Item = T> + 'static,
    T: 'static,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    CF: Fn(T) -> V + 'static,
    V: IntoView,
{
    KeyedList {
        each,
        key,
        children,
        _marker: std::marker::PhantomData,
    }
}

/// Alias for [`for_each`], matching Leptos / Tachys `keyed` naming.
pub fn keyed<IF, I, T, KF, K, CF, V>(
    each: IF,
    key: KF,
    children: CF,
) -> KeyedList<IF, I, T, KF, K, CF, V>
where
    IF: Fn() -> I + 'static,
    I: IntoIterator<Item = T> + 'static,
    T: 'static,
    KF: Fn(&T) -> K + 'static,
    K: Eq + Hash + 'static,
    CF: Fn(T) -> V + 'static,
    V: IntoView,
{
    for_each(each, key, children)
}
