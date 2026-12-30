import AppKit
import Foundation

@MainActor
final class DemoAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private var window: NSWindow?
    private var lynxView: OpaquePointer?
    private var hostToken: UInt64 = 0
    private var rustRenderer: UnsafeMutableRawPointer?
    private var scale: CGFloat = 2.0

    func applicationDidFinishLaunching(_ notification: Notification) {
        let width: CGFloat = 440
        let height: CGFloat = 740
        let frame = NSRect(x: 0, y: 0, width: width, height: height)

        let window = NSWindow(
            contentRect: frame,
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        window.title = "Lynx Native Renderer · Pure Rust · Clay Swift"
        window.delegate = self
        window.center()

        let contentView = NSView(frame: frame)
        window.contentView = contentView
        self.window = window

        let backingScale = window.backingScaleFactor
        scale = backingScale > 0 ? backingScale : (NSScreen.main?.backingScaleFactor ?? 2.0)

        guard let builder = lynx_view_builder_create() else {
            fputs("[macos-demo] lynx_view_builder_create failed\n", stderr)
            NSApp.terminate(nil)
            return
        }
        var x: Float = 0
        var y: Float = 0
        var w = Float(width)
        var h = Float(height)
        var s = Float(scale)
        lynx_view_builder_set_screen_size(builder, &w, &h, &s)
        lynx_view_builder_set_frame(builder, &x, &y, &w, &h)
        lynx_view_builder_set_parent(builder, Unmanaged.passUnretained(contentView).toOpaque())
        lynx_view_builder_set_enable_js_runtime(builder, false)
        if let icuPath = Bundle.main.path(forResource: "icudtl", ofType: "dat") {
            icuPath.withCString { lynx_view_builder_set_icu_data_path(builder, $0) }
        }

        let view = lynx_view_create(builder, nil)
        lynx_view_builder_release(builder)
        guard let view else {
            fputs("[macos-demo] lynx_view_create failed\n", stderr)
            NSApp.terminate(nil)
            return
        }
        lynxView = view

        let host = lynx_view_register_native_renderer_host(view)
        guard host != 0 else {
            fputs("[macos-demo] lynx_view_register_native_renderer_host failed\n", stderr)
            NSApp.terminate(nil)
            return
        }
        hostToken = host

        guard let renderer = lynx_native_demo_mount(host, { lynx_renderer_get_api() }) else {
            fputs("[macos-demo] lynx_native_demo_mount failed\n", stderr)
            NSApp.terminate(nil)
            return
        }
        rustRenderer = renderer

        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    func windowDidResize(_ notification: Notification) {
        guard let view = lynxView, let contentView = window?.contentView else { return }
        let size = contentView.bounds.size
        if let backing = window?.backingScaleFactor, backing > 0 {
            scale = backing
        }
        var x: Float = 0
        var y: Float = 0
        var w = Float(size.width)
        var h = Float(size.height)
        lynx_view_update_screen_metrics_v2(view, w, h, Float(scale))
        lynx_view_set_frame(view, &x, &y, &w, &h)
    }

    func windowWillClose(_ notification: Notification) {
        if let renderer = rustRenderer {
            lynx_native_demo_destroy(renderer)
            rustRenderer = nil
        }
        if let view = lynxView, hostToken != 0 {
            _ = lynx_view_unregister_native_renderer_host(view, hostToken)
            hostToken = 0
        }
        if let view = lynxView {
            lynx_view_release(view)
            lynxView = nil
        }
        NSApp.terminate(nil)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let delegate = DemoAppDelegate()
    app.delegate = delegate
    app.run()
}
