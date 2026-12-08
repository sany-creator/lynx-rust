//! Lightweight runtime CSS rule matcher used as a fallback for `text/css` stylesheets
//! on hosts that only support compiled Lynx CSS fragments (`!Capabilities::TEXT_CSS`).
//!
//! Supports standard simple and compound selectors (`.class`, `#id`, `tag`, `button.primary`,
//! `.btn.active`, comma-separated lists) with standard CSS `(id, class, tag, order)` specificity.

use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct CompoundSelector {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
}

impl CompoundSelector {
    fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.is_empty() {
            return None;
        }
        // Reject combinators / pseudo-selectors we don't evaluate in the simple matcher.
        if s.contains(char::is_whitespace)
            || s.contains('>')
            || s.contains('+')
            || s.contains('~')
            || s.contains('[')
            || s.contains(':')
        {
            return None;
        }

        let mut tag = None;
        let mut id = None;
        let mut classes = Vec::new();

        let bytes = s.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'.' => {
                    i += 1;
                    let start = i;
                    while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'#' {
                        i += 1;
                    }
                    let name = &s[start..i];
                    if name.is_empty() {
                        return None;
                    }
                    classes.push(name.to_owned());
                }
                b'#' => {
                    i += 1;
                    let start = i;
                    while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'#' {
                        i += 1;
                    }
                    let name = &s[start..i];
                    if name.is_empty() {
                        return None;
                    }
                    id = Some(name.to_owned());
                }
                _ => {
                    let start = i;
                    while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'#' {
                        i += 1;
                    }
                    let name = &s[start..i];
                    if name != "*" {
                        tag = Some(name.to_owned());
                    }
                }
            }
        }

        Some(Self { tag, id, classes })
    }

    fn specificity(&self) -> (usize, usize, usize) {
        (
            usize::from(self.id.is_some()),
            self.classes.len(),
            usize::from(self.tag.is_some()),
        )
    }

    fn matches(&self, tag: &str, id: Option<&str>, classes: &[String]) -> bool {
        if let Some(ref expected_tag) = self.tag {
            if expected_tag != tag {
                return false;
            }
        }
        if let Some(ref expected_id) = self.id {
            if id != Some(expected_id.as_str()) {
                return false;
            }
        }
        for cls in &self.classes {
            if !classes.iter().any(|c| c == cls) {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Debug)]
struct StyleRule {
    selector: CompoundSelector,
    declarations: Vec<(String, String)>,
    order: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct StyleSheetEngine {
    rules: Vec<StyleRule>,
}

impl StyleSheetEngine {
    pub(crate) fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub(crate) fn add_css(&mut self, css: &str) {
        let stripped = strip_css_comments(css);
        let mut rest = stripped.as_str();
        while let Some(open_idx) = rest.find('{') {
            let selector_part = &rest[..open_idx];
            let after_open = &rest[open_idx + 1..];
            let Some(close_idx) = after_open.find('}') else {
                break;
            };
            let body_part = &after_open[..close_idx];
            rest = &after_open[close_idx + 1..];

            let declarations = parse_declarations(body_part);
            if declarations.is_empty() {
                continue;
            }

            for raw_sel in selector_part.split(',') {
                if let Some(selector) = CompoundSelector::parse(raw_sel) {
                    let order = self.rules.len();
                    self.rules.push(StyleRule {
                        selector,
                        declarations: declarations.clone(),
                        order,
                    });
                }
            }
        }
    }

    /// Resolves all declarations matching `(tag, id, classes)` ordered by CSS specificity.
    pub(crate) fn resolve(
        &self,
        tag: &str,
        id: Option<&str>,
        classes: &[String],
    ) -> HashMap<String, String> {
        let mut matched: Vec<&StyleRule> = self
            .rules
            .iter()
            .filter(|rule| rule.selector.matches(tag, id, classes))
            .collect();
        matched.sort_by_key(|r| (r.selector.specificity(), r.order));

        let mut out = HashMap::new();
        for rule in matched {
            for (prop, val) in &rule.declarations {
                out.insert(prop.clone(), val.clone());
            }
        }
        out
    }
}

fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn parse_declarations(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for decl in body.split(';') {
        let decl = decl.trim();
        if decl.is_empty() {
            continue;
        }
        let Some((prop, val)) = decl.split_once(':') else {
            continue;
        };
        let prop = prop.trim();
        let val = val.trim();
        if !prop.is_empty() && !val.is_empty() {
            out.push((prop.to_owned(), val.to_owned()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::StyleSheetEngine;

    #[test]
    fn resolves_tag_class_compound_and_id_by_specificity() {
        let mut engine = StyleSheetEngine::default();
        engine.add_css(
            r#"
            /* base styles */
            button { background-color: #E2E8F0; border-radius: 8px; }
            .btn { background-color: #CBD5E1; padding-left: 12px; }
            .btn.primary { background-color: #2563EB; color: #FFFFFF; }
            #hero-btn { border-radius: 16px; }
            "#,
        );

        let base = engine.resolve("button", None, &[]);
        assert_eq!(
            base.get("background-color").map(String::as_str),
            Some("#E2E8F0")
        );
        assert_eq!(base.get("border-radius").map(String::as_str), Some("8px"));

        let primary = engine.resolve(
            "button",
            Some("hero-btn"),
            &["btn".to_owned(), "primary".to_owned()],
        );
        assert_eq!(
            primary.get("background-color").map(String::as_str),
            Some("#2563EB")
        );
        assert_eq!(primary.get("color").map(String::as_str), Some("#FFFFFF"));
        assert_eq!(
            primary.get("padding-left").map(String::as_str),
            Some("12px")
        );
        assert_eq!(
            primary.get("border-radius").map(String::as_str),
            Some("16px")
        );
    }
}
