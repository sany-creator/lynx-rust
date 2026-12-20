//! Win32 window policy, placement and visibility. The choice of pixel
//! transport is independent of activation, stacking and hit testing.
use super::{
    Error, HostCapabilities, Status, Window, WindowConfig, WindowPresentation, window_hwnd,
};
use crate::OverlayAnchor;
use std::{io, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
use winit::platform::windows::MonitorHandleExtWindows;

pub(super) fn capabilities() -> HostCapabilities {
    HostCapabilities::WINDOW
        .union(HostCapabilities::DIALOG)
        .union(HostCapabilities::SHEET)
        .union(HostCapabilities::HEADLESS)
        .union(HostCapabilities::MULTI_WINDOW)
        .union(HostCapabilities::OVERLAY)
        .union(HostCapabilities::NON_ACTIVATING)
        .union(HostCapabilities::TRANSPARENT)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Plan {
    pub alpha: bool,
    pub focusable: bool,
    pub anchor: Option<OverlayAnchor>,
}

impl Plan {
    pub fn resolve(config: &WindowConfig) -> Result<Self, Error> {
        if config.presentation != WindowPresentation::Window && config.overlay_anchor.is_some() {
            return Err(Error::new(
                Status::Unsupported,
                "screen anchors require Window presentation",
            ));
        }
        // UpdateLayeredWindow supplies the entire HWND, including any non-client area.
        if config.transparent && config.decorations {
            return Err(Error::new(
                Status::Unsupported,
                "per-pixel transparency on Windows requires decorations=false",
            ));
        }
        Ok(Self {
            alpha: config.transparent,
            focusable: config.focusable,
            anchor: config.overlay_anchor,
        })
    }

    fn style(self, mut style: u32) -> u32 {
        if self.alpha {
            style |= WS_EX_LAYERED;
        }
        if !self.focusable {
            style |= WS_EX_NOACTIVATE;
        }
        if self.anchor.is_some() {
            style = (style & !WS_EX_APPWINDOW) | WS_EX_TOOLWINDOW;
        }
        style
    }

    pub fn prepare(self, window: &Window) -> io::Result<()> {
        let hwnd = window_hwnd(window);
        // SAFETY: styles are read and updated on the HWND's owning thread.
        unsafe {
            SetLastError(0);
            let old = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if old == 0 && GetLastError() != 0 {
                return Err(io::Error::last_os_error());
            }
            let style = self.style(old);
            if style != old {
                SetLastError(0);
                if SetWindowLongW(hwnd, GWL_EXSTYLE, style as i32) == 0 && GetLastError() != 0 {
                    return Err(io::Error::last_os_error());
                }
                if SetWindowPos(
                    hwnd,
                    null_mut(),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
        }
        Ok(())
    }

    pub fn set_visible(self, window: &Window, visible: bool) -> io::Result<()> {
        if !self.alpha && self.focusable && self.anchor.is_none() {
            window.set_visible(visible);
            return Ok(());
        }
        // A winit visibility change can replay its own extended styles.
        // Keep windows with native styles on one show/hide path.
        let mut flags = SWP_NOSIZE | SWP_NOMOVE;
        flags |= if visible {
            SWP_SHOWWINDOW
        } else {
            SWP_HIDEWINDOW
        };
        if !visible || !self.focusable {
            flags |= SWP_NOACTIVATE;
        }
        let order = if visible && self.anchor.is_some() {
            HWND_TOPMOST
        } else {
            flags |= SWP_NOZORDER;
            null_mut()
        };
        // SAFETY: no pointer arguments besides the live window and z-order constant.
        if unsafe { SetWindowPos(window_hwnd(window), order, 0, 0, 0, 0, flags) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn position(anchor: OverlayAnchor, work: RECT, scale: f64, width: f64, height: f64) -> (i32, i32) {
    let (x, y) = anchor.resolve_top_left(
        0.0,
        0.0,
        (f64::from(work.right) - f64::from(work.left)) / scale,
        (f64::from(work.bottom) - f64::from(work.top)) / scale,
        width,
        height,
    );
    (
        (f64::from(work.left) + x * scale).round() as i32,
        (f64::from(work.top) + y * scale).round() as i32,
    )
}

// Choose the foreground monitor on show. Reflow on that window's own
// monitor after resize/DPI changes, never in response to unrelated frames.
pub(super) fn place(window: &Window, anchor: OverlayAnchor, showing: bool) -> io::Result<()> {
    // SAFETY: monitor APIs do not retain the stack-local MONITORINFO.
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = unsafe {
        let target = if showing {
            GetForegroundWindow()
        } else {
            window_hwnd(window)
        };
        let monitor = MonitorFromWindow(target, MONITOR_DEFAULTTOPRIMARY);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return Err(io::Error::last_os_error());
        }
        monitor
    };
    let scale = window
        .available_monitors()
        .find(|m| m.hmonitor() as HMONITOR == monitor)
        .ok_or_else(|| io::Error::other("target monitor disappeared"))?
        .scale_factor();
    let size = window.outer_size().to_logical::<f64>(window.scale_factor());
    let (x, y) = position(anchor, info.rcWork, scale, size.width, size.height);
    // SAFETY: moving the owned HWND, without changing focus or stacking.
    if unsafe {
        SetWindowPos(
            window_hwnd(window),
            null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ScreenAnchor;

    #[test]
    fn independent_window_features() {
        for alpha in [true, false] {
            for focusable in [true, false] {
                for anchored in [true, false] {
                    let mut cfg = WindowConfig::default()
                        .with_decorations(false)
                        .with_transparent(alpha)
                        .with_focusable(focusable);
                    if anchored {
                        cfg = cfg.with_overlay_anchor(OverlayAnchor::default());
                    }
                    let style = Plan::resolve(&cfg).unwrap().style(WS_EX_APPWINDOW);
                    assert_eq!(style & WS_EX_LAYERED != 0, alpha);
                    assert_eq!(style & WS_EX_NOACTIVATE != 0, !focusable);
                    assert_eq!(style & WS_EX_TOOLWINDOW != 0, anchored);
                    assert_eq!(style & WS_EX_APPWINDOW != 0, !anchored);
                    assert_eq!(style & WS_EX_TRANSPARENT, 0);
                }
            }
        }
        for cap in [
            HostCapabilities::OVERLAY,
            HostCapabilities::NON_ACTIVATING,
            HostCapabilities::TRANSPARENT,
        ] {
            assert!(capabilities().contains(cap));
        }
    }

    #[test]
    fn reject_conflicts_before_queueing() {
        assert!(Plan::resolve(&WindowConfig::default().with_transparent(true)).is_err());
        for presentation in [WindowPresentation::Sheet, WindowPresentation::Dialog] {
            let cfg = WindowConfig {
                presentation,
                ..WindowConfig::default()
            };
            assert!(Plan::resolve(&cfg).unwrap().anchor.is_none());
            assert!(Plan::resolve(&cfg.with_overlay_anchor(OverlayAnchor::default())).is_err());
        }
    }

    #[test]
    fn offsets_use_destination_dpi_and_physical_work_origin() {
        let work = RECT {
            left: -1920,
            top: -100,
            right: 0,
            bottom: 950,
        };
        for (dpi, expected) in [(1.0, (-210, 830)), (1.5, (-315, 770)), (2.0, (-420, 710))] {
            assert_eq!(
                position(
                    OverlayAnchor::new(ScreenAnchor::BottomRight, 10., 20.),
                    work,
                    dpi,
                    200.,
                    100.
                ),
                expected
            );
        }
        assert_eq!(
            position(
                OverlayAnchor::new(ScreenAnchor::Center, 0., 0.),
                work,
                1.5,
                200.,
                100.
            ),
            (-1110, 350)
        );
    }
}
