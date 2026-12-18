# Future directions

## Dioxus with native Lynx elements

**Status: proposed experiment.** Keep the Dioxus programming model (`rsx!`,
components, props, hooks and signals) and explore two ways to describe a page:

| Option | What authors write | How updates reach LynxEngine |
| --- | --- | --- |
| `lynx-dom` bridge (current) | HTML-style elements and events such as `div`, `span` and `onclick` | The adapter maps tags and events, applies default styles and inserts wrappers where needed. |
| Direct Lynx (proposed) | Lynx elements such as `view`, `text`, `image` and `scroll-view`, with Lynx attributes and events such as `tap` | The adapter sends Dioxus mutations to `lynx-renderer` without the HTML compatibility rules in `lynx-dom`. |

For example, the bridge can turn a `div` with vertical overflow into a
`scroll-view` and wrap bare text in a `text` node. In direct mode the author
would declare both elements explicitly. Explore how far the DSL can enforce
supported attributes and parent-child relationships at compile time.

The performance hypothesis is that explicit structure reduces translation
work and implicit node creation. Both options still use Dioxus reconciliation.
Compare equivalent scrolling lists on native and Wasm targets, measuring
initial mount time, update time, node count and allocations. Use those results
and the extra authoring effort to decide whether to offer both options.

## Wasm application boundary

**Status: open.** Should a guest remain an embeddable page, or can it also
serve as an application that requests native windows and system services?
The [current architecture](architecture.md#open-question-wasm-pages-or-standalone-applications)
supports host-managed pages.

Use concrete examples to decide:

- **Initial presentation:** Should a calculator guest be able to suggest a
  size and title before mounting? How should an embedding host handle those
  preferences when replacing a page inside an existing window?
- **Runtime control:** Should a guest be able to request resizing, closing or
  opening another window? What happens when the host or platform declines?
- **Permissions and compatibility:** Which capabilities, if any, should a
  downloaded guest receive? How would guests discover them and continue to
  run on older hosts or platforms without desktop windows?

These questions do not reserve ABI names or commit the project to a new API.
