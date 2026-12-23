//! Linux text services for the focused Clay editable. No text or selection
//! survives an event here: pointer edits and programmatic changes belong to Clay.
use super::*;
use crate::WindowInput::{self, *};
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

    fn edit(&mut self, event: &WindowInput, emacs: bool, killed: &mut String) -> bool {
        let composing = !self.composition.is_empty();
        match event {
            Preedit(s) if !composing && s.is_empty() => return false,
            Preedit(s) | Text(s) => {
                self.replace(
                    if composing {
                        self.composition.clone()
                    } else {
                        self.selection.clone()
                    },
                    s,
                    matches!(event, Preedit(_)),
                );
                return true;
            }
            FocusLost if composing => {
                self.replace(self.composition.clone(), "", false);
                return true;
            }
            _ if composing => return false,
            Ctrl('a') if !emacs => {
                self.selection = 0..self.text.len();
                return true;
            }
            Ctrl(_) if !emacs => return false,
            Ctrl('y') => {
                self.replace(self.selection.clone(), killed, false);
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
            Home | End | Left | Right | Ctrl('a' | 'e' | 'b' | 'f') => {
                let pos = match event {
                    Home | Ctrl('a') => 0,
                    End | Ctrl('e') => self.text.len(),
                    Left | Ctrl('b') => {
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
            Ctrl('u') => 0..b,
            Ctrl('k') => a..self.text.len(),
            Ctrl('w') => {
                self.text[..a]
                    .unicode_word_indices()
                    .next_back()
                    .map_or(0, |(i, _)| i)..b
            }
            Backspace | Delete | Ctrl('h' | 'd') if a != b => a..b,
            Backspace | Ctrl('h') => prev()..a,
            Delete | Ctrl('d') => b..next(),
            _ => return false,
        };
        if !range.is_empty() && matches!(event, Ctrl('u' | 'k' | 'w')) {
            *killed = self.text[range.clone()].into();
        }
        self.replace(range, "", false);
        true
    }
}

impl MountedLynxView {
    pub(super) fn handle_input(
        &mut self,
        dylib: &LynxDylib,
        event: WindowInput,
        caret: Option<usize>,
    ) -> bool {
        let handled = self.edit_input(dylib, &event, caret);
        if let Some(callback) = &self.on_input {
            callback(event)
        }
        handled
    }

    fn edit_input(&mut self, dylib: &LynxDylib, event: &WindowInput, caret: Option<usize>) -> bool {
        if matches!(event, Scroll(_) | Up | Down | Enter | Escape) {
            return false;
        }
        let renderer = self.windowless_renderer;
        let Some(api) = dylib.editing else {
            if let Text(s) = event {
                dispatch_synthesized_text(dylib, renderer, s);
                return true;
            }
            return false;
        };
        let mut state: Option<Snapshot> = None;
        unsafe { (api.get)(renderer, (&raw mut state).cast(), receive) };
        let Some(mut state) = state else { return false };
        if matches!(event, Ctrl('v')) && state.composition.is_empty() {
            let text = read_clipboard_text(&self.shared);
            if text.is_empty() {
                return true;
            }
            state.replace(state.selection.clone(), &text, false);
        } else if !state.edit(event, self.emacs_bindings, &mut self.killed) {
            return false;
        }
        if let Preedit(text) = event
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
    fn edits_that_join_graphemes_keep_the_caret_on_a_boundary() {
        for (input, event, expected) in [
            ("👩💻", Text("\u{200d}".into()), "👩‍💻"),
            ("👩💻", Ctrl('y'), "👩‍💻"),
            ("🇨x🇳", Backspace, "🇨🇳"),
        ] {
            let mut s = Snapshot::default();
            let mut killed = String::new();
            s.edit(&Text("\u{200d}".into()), true, &mut killed);
            s.edit(&Ctrl('u'), true, &mut killed);
            s.edit(&Text(input.into()), true, &mut killed);
            s.edit(&Ctrl('b'), true, &mut killed);
            s.edit(&event, true, &mut killed);
            assert_eq!(s.text, expected);
            assert_eq!(s.selection.start, expected.len());
            s.edit(&Backspace, true, &mut killed);
            assert_eq!(s.text, "");
        }
    }

    #[test]
    fn word_cut_includes_trailing_punctuation_and_spaces() {
        for (input, remaining) in [("foo bar.", "foo "), ("foo bar...  ", "foo "), ("?!", "")] {
            let mut s = Snapshot::default();
            let mut killed = String::new();
            s.edit(&Text(input.into()), true, &mut killed);
            s.edit(&Ctrl('w'), true, &mut killed);
            assert_eq!(s.text, remaining);
            s.edit(&Ctrl('y'), true, &mut killed);
            assert_eq!(s.text, input);
        }
    }

    #[test]
    fn edit_in_the_middle_without_splitting_graphemes() {
        let mut s = Snapshot::default();
        let mut killed = String::new();
        s.edit(&Text("终e\u{301}端".into()), true, &mut killed);
        s.edit(&Ctrl('b'), true, &mut killed);
        s.edit(&Ctrl('h'), true, &mut killed);
        assert_eq!(s.text, "终端");
        assert_eq!(s.selection.start, "终".len());
        s.edit(&Preedit("wen".into()), true, &mut killed);
        s.edit(&Ctrl('a'), true, &mut killed);
        assert_eq!(s.text, "终wen端");
        assert_eq!(s.selection.start, "终wen".len());
        s.edit(&Text("文".into()), true, &mut killed);
        s.edit(&Ctrl('a'), true, &mut killed);
        s.edit(&Ctrl('f'), true, &mut killed);
        s.edit(&Ctrl('d'), true, &mut killed);
        assert_eq!(s.text, "终端");
        s.edit(&Ctrl('e'), true, &mut killed);
        s.edit(&Backspace, true, &mut killed);
        assert_eq!(s.text, "终");
    }

    #[test]
    fn cuts_and_yanks_follow_the_caret() {
        let mut s = Snapshot::default();
        let mut killed = String::new();
        s.edit(&Text("one two  三".into()), true, &mut killed);
        s.edit(&Ctrl('b'), true, &mut killed);
        s.edit(&Ctrl('w'), true, &mut killed);
        assert_eq!(s.text, "one 三");
        assert_eq!(s.selection.start, "one ".len());
        s.edit(&Ctrl('y'), true, &mut killed);
        assert_eq!(s.text, "one two  三");
        s.edit(&Ctrl('u'), true, &mut killed);
        assert_eq!(s.text, "三");
        s.edit(&Ctrl('y'), true, &mut killed);
        s.edit(&Ctrl('k'), true, &mut killed);
        assert_eq!(s.text, "one two  ");
        s.edit(&Ctrl('a'), true, &mut killed);
        s.edit(&Ctrl('y'), true, &mut killed);
        assert_eq!(s.text, "三one two  ");
    }

    #[test]
    fn composition_replaces_preedit_and_cancel_restores_insertion_point() {
        let mut s = Snapshot {
            text: "😀ab".into(),
            selection: 4..5,
            ..Default::default()
        };
        let mut killed = String::new();
        for text in ["n", "ni", ""] {
            s.edit(&Preedit(text.into()), true, &mut killed);
        }
        assert_eq!(s.text, "😀b");
        assert_eq!(s.selection, 4..4);
        assert_eq!(byte_offset(&s.text, 1), None);
        assert_eq!(byte_offset(&s.text, 2), Some(4));
    }
}
