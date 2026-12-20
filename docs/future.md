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

## Host window focus / activation API

**Status: proposed TODO.** Add a best-effort `focus` / `activate` method on
`WindowHandle` and `HostBackend` (e.g., to raise an existing window from a
single-instance lock handler). Callers should treat `Ok(())` as "activation
request sent", not a guarantee that focus changed, since modern desktops apply
focus-stealing prevention.

Model an optional activation token explicitly in the request (for example,
`FocusRequest { activation_token: Option<String> }`) so Wayland can consume an
`XDG_ACTIVATION_TOKEN` forwarded from the launcher while other platforms ignore
it:

| Platform | Planned mechanism | Key constraint |
| --- | --- | --- |
| macOS (`objc2-app-kit`) | `deminiaturize` if minimized, `NSApplication::activate` (`activateIgnoringOtherApps` on older releases), then `makeKeyAndOrderFront` | System may still restrict activation without foreground privileges. |
| Windows (`winit`) | `set_minimized(false)` if minimized, then `Window::focus_window()` (`SetForegroundWindow`) | Foreground lock blocks background callers unless permission is granted (`AllowSetForegroundWindow`); falls back to taskbar attention. |
| Linux X11 (`winit`) | `Window::focus_window()` (`_NET_ACTIVE_WINDOW`) | Strict WMs may downgrade the request to an urgency hint. |
| Linux Wayland (`wayland-client`) | Consume `XDG_ACTIVATION_TOKEN` via `xdg_activation_v1::activate(token, wl_surface)` | Unauthenticated `focus_window()` calls are generally ignored by compositors; without a token, fall back to `request_user_attention`. |

Do not put compositor-specific IPC (such as `niri` commands) in `lynx-host`;
keep any compositor-specific fallback in the embedding app.

