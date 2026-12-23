//! Linux text services for the focused Clay editable. Preserve replaced
//! text only for the lifetime of an IME composition.
use super::Input::*;
use super::*;
use crate::WindowInput::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

type Renderer = *mut LynxWindowlessRendererOpaque;
type Receive = unsafe extern "C" fn(*mut c_void, *const c_char, i32, i32, i32, i32);

#[derive(Clone, Copy)]
pub(super) struct Api {
    get: unsafe extern "C" fn(Renderer, *mut c_void, Receive) -> bool,
    set: unsafe extern "C" fn(Renderer, *const c_char, i32, i32, i32, i32) -> bool,
}

impl Api {
    pub(super) unsafe fn load(handle: *mut c_void) -> Option<Self> {
        unsafe {
            Some(Self {
                get: LynxDylib::try_load_symbol(
                    handle,
                    "lynx_windowless_renderer_get_editing_state",
                )?,
                set: LynxDylib::try_load_symbol(
                    handle,
                    "lynx_windowless_renderer_set_editing_state",
                )?,
            })
        }
    }
}

#[derive(Default)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
    composition: Range<usize>,
}

fn byte_offset(s: &str, units: i32) -> Option<usize> {
    let mut remaining = usize::try_from(units).ok()?;
    for (i, c) in s.char_indices() {
        if remaining == 0 {
            return Some(i);
        }
        remaining = remaining.checked_sub(c.len_utf16())?;
    }
    (remaining == 0).then_some(s.len())
}

unsafe extern "C" fn receive(
    context: *mut c_void,
    text: *const c_char,
    base: i32,
    extent: i32,
    start: i32,
    end: i32,
) {
    // get calls us synchronously, borrowing both the string and output slot.
    let Ok(s) = (unsafe { CStr::from_ptr(text) }).to_str() else {
        return;
    };
    let [Some(a), Some(b), Some(c), Some(d)] =
        [base.min(extent), base.max(extent), start, end].map(|i| byte_offset(s, i))
    else {
        return;
    };
    if c > d {
        return;
    }
    unsafe {
        *context.cast::<Option<Snapshot>>() = Some(Snapshot {
            text: s.into(),
            selection: a..b,
            composition: c..d,
        })
    };
}

impl Snapshot {
    fn replace(&mut self, range: Range<usize>, insert: &str, preedit: bool) {
        let start = range.start;
        let end = start + insert.len();
        self.text.replace_range(range, insert);
        self.composition = if preedit { start..end } else { 0..0 };
        let caret = if preedit {
            end
        } else {
            self.text
                .grapheme_indices(true)
                .find(|(i, _)| *i >= end)
                .map_or(self.text.len(), |(i, _)| i)
        };
        self.selection = caret..caret;
    }

    fn edit(&mut self, event: &Input, composition: &mut Composition) -> bool {
        let composing = !self.composition.is_empty();
        match event {
            Window(Preedit(s)) if s.is_empty() => return composition.cancel(self),
            Window(FocusLost) => return composition.cancel(self),
            Window(Preedit(s)) | Window(Text(s)) => {
                let preedit = matches!(event, Window(Preedit(_)));
                if !preedit {
                    composition.replaced = None;
                } else if !composing {
                    composition.replaced = Some(self.text[self.selection.clone()].to_owned());
                }
                self.replace(
                    if composing {
                        self.composition.clone()
                    } else {
                        self.selection.clone()
                    },
                    s,
                    preedit,
                );
                return true;
            }
            _ if composing => return false,
            Window(Ctrl('a')) => {
                self.selection = 0..self.text.len();
                return true;
            }
            _ => {}
        }
        let (a, b) = (self.selection.start, self.selection.end);
        let prev = || {
            self.text[..a]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        };
        let next = || b + self.text[b..].graphemes(true).next().map_or(0, str::len);
        let range = match event {
            Home | End | Left | Right => {
                let pos = match event {
                    Home => 0,
                    End => self.text.len(),
                    Left => {
                        if a == b {
                            prev()
                        } else {
                            a
                        }
                    }
                    _ => {
                        if a == b {
                            next()
                        } else {
                            b
                        }
                    }
                };
                self.selection = pos..pos;
                return true;
            }
            Window(Backspace) | Delete if a != b => a..b,
            Window(Backspace) => prev()..a,
            Delete => b..next(),
            _ => return false,
        };
        self.replace(range, "", false);
        true
    }
}

#[derive(Default)]
pub(super) struct Composition {
    replaced: Option<String>,
}
impl Composition {
    fn cancel(&mut self, state: &mut Snapshot) -> bool {
        let old = self.replaced.take();
        if state.composition.is_empty() {
            return false;
        }
        let start = state.composition.start;
        let text = old.as_deref().unwrap_or_default();
        state.replace(state.composition.clone(), text, false);
        state.selection = start..start + text.len();
        true
    }
}

impl MountedLynxView {
    pub(super) fn handle_input(
        &mut self,
        dylib: &LynxDylib,
        event: Input,
        caret: Option<usize>,
    ) -> bool {
        let handled = self.edit_input(dylib, &event, caret);
        if let Window(event) = event
            && let Some(callback) = &self.on_input
        {
            callback(event)
        }
        handled
    }

    fn edit_input(&mut self, dylib: &LynxDylib, event: &Input, caret: Option<usize>) -> bool {
        if matches!(event, Window(Scroll(_) | Up | Down | Enter | Escape)) {
            return false;
        }
        let renderer = self.windowless_renderer;
        let Some(api) = dylib.editing else {
            if let Window(Text(s)) = event {
                dispatch_synthesized_text(dylib, renderer, s);
                return true;
            }
            return false;
        };
        let mut state: Option<Snapshot> = None;
        unsafe { (api.get)(renderer, (&raw mut state).cast(), receive) };
        let Some(mut state) = state else { return false };
        if matches!(event, Window(Ctrl('v'))) && state.composition.is_empty() {
            let text = read_clipboard_text(&self.shared);
            if text.is_empty() {
                return true;
            }
            state.replace(state.selection.clone(), &text, false);
        } else if !state.edit(event, &mut self.composition) {
            return false;
        }
        if let Window(Preedit(text)) = event
            && !text.is_empty()
            && let Some(offset) = caret.filter(|&i| text.is_char_boundary(i))
        {
            let pos = state.composition.start + offset;
            state.selection = pos..pos;
        }
        let units = |i| state.text[..i].encode_utf16().count() as i32;
        let Ok(text) = CString::new(state.text.as_bytes()) else {
            return false;
        };
        unsafe {
            (api.set)(
                renderer,
                text.as_ptr(),
                units(state.selection.start),
                units(state.selection.end),
                units(state.composition.start),
                units(state.composition.end),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_and_blur_restore_selected_text() {
        for event in [Preedit(String::new()), FocusLost] {
            let mut state = Snapshot {
                text: "abc".into(),
                selection: 1..2,
                ..Default::default()
            };
            let mut ime = Composition::default();
            for s in ["n", "ni"] {
                state.edit(&Window(Preedit(s.into())), &mut ime);
            }
            assert_eq!(state.text, "anic");
            state.edit(&Window(event), &mut ime);
            assert_eq!(state.text, "abc");
            assert_eq!(state.selection, 1..2);
        }
    }
    #[test]
    fn commit_replaces_selection_once() {
        let mut state = Snapshot {
            text: "😀ab".into(),
            selection: 4..5,
            ..Default::default()
        };
        let mut ime = Composition::default();
        for event in [
            Preedit("ni".into()),
            Text("你".into()),
            Preedit(String::new()),
        ] {
            state.edit(&Window(event), &mut ime);
        }
        assert_eq!(state.text, "😀你b");
        assert_eq!(state.selection, 7..7);
        assert_eq!(byte_offset(&state.text, 1), None);
        assert_eq!(byte_offset(&state.text, 2), Some(4));
    }
    #[test]
    fn deletion_respects_joined_graphemes() {
        let mut state = Snapshot::default();
        let mut ime = Composition::default();
        for event in [
            Window(Text("👩💻".into())),
            Left,
            Window(Text("\u{200d}".into())),
            Window(Backspace),
        ] {
            state.edit(&event, &mut ime);
        }
        assert_eq!(state.text, "");
    }
}
