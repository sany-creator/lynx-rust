//! A top-down, premultiplied BGRA surface owned by the window thread.
use super::FrameBuffer;
use std::{io, mem::size_of, ptr::null_mut, sync::Mutex};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

#[derive(Default)]
pub(super) struct LayeredSurface(Option<Bitmap>);

impl LayeredSurface {
    pub fn present(
        &mut self,
        hwnd: HWND,
        frame: &Mutex<FrameBuffer>,
        width: u32,
        height: u32,
    ) -> io::Result<bool> {
        if width == 0 || height == 0 {
            return Ok(false);
        }
        let size = (width, height);
        if self.0.as_ref().map(|b| b.size) != Some(size) {
            self.0 = Some(Bitmap::new(width, height)?);
        }
        let bitmap = self.0.as_ref().unwrap();
        // Flush any GDI operations using the previous frame before writing the DIB.
        unsafe {
            GdiFlush();
        }
        {
            let fb = frame
                .lock()
                .map_err(|_| io::Error::other("frame lock poisoned"))?;
            // A frame rendered before a resize must not resize the HWND back.
            if (fb.width, fb.height) != (width as usize, height as usize) {
                return Ok(false);
            }
            bitmap.copy(&fb.pixels)?;
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // SAFETY: bitmap remains selected and the HWND belongs to this thread.
        // Placement is independent of frame delivery. Never hold the frame lock here.
        let ok = unsafe {
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                null_mut(),
                &SIZE {
                    cx: width as i32,
                    cy: height as i32,
                },
                bitmap.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(true)
    }
}

struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u32,
    size: (u32, u32),
}

impl Bitmap {
    fn new(width: u32, height: u32) -> io::Result<Self> {
        if width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || u64::from(width) * u64::from(height) > u64::from(u32::MAX) / 4
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid DIB extent",
            ));
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: the DC and bitmap are owned exclusively here. Drop also
        // handles partial initialization when a Win32 operation fails.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut surface = Self {
                dc,
                bitmap: null_mut(),
                previous: null_mut(),
                bits: null_mut(),
                size: (width, height),
            };
            let mut bits = null_mut();
            surface.bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if surface.bitmap.is_null() || bits.is_null() {
                return Err(io::Error::last_os_error());
            }
            surface.bits = bits.cast();
            surface.previous = SelectObject(dc, surface.bitmap);
            if surface.previous.is_null() {
                return Err(io::Error::last_os_error());
            }
            Ok(surface)
        }
    }

    fn copy(&self, pixels: &[u32]) -> io::Result<()> {
        if pixels.len() != self.size.0 as usize * self.size.1 as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "incorrect DIB pixel count",
            ));
        }
        // SAFETY: top-down 32-bit rows have no padding; the checked slice
        // matches the allocation exactly and comes from separate Rust storage.
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.bits, pixels.len());
        }
        Ok(())
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        // SAFETY: restore the borrowed stock object before releasing our own handles.
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run in a dedicated test process. Never create a window on the interactive desktop.
    #[test]
    #[ignore = "requires permission to create a private Windows desktop"]
    fn isolated_layered_window_lifecycle() {
        use super::super::{Plan, WindowConfig, window_hwnd};
        use std::ptr::null;
        use windows_sys::Win32::System::StationsAndDesktops::*;
        use winit::window::WindowAttributes;
        use winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows};

        let name: Vec<_> = format!("LynxHostTest-{}\0", std::process::id())
            .encode_utf16()
            .collect();
        // SAFETY: a private desktop stays alive until the test UI thread exits.
        let desktop =
            unsafe { CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null()) };
        assert!(!desktop.is_null());
        let handle = desktop as usize;
        let result = std::thread::spawn(move || {
            assert_ne!(unsafe { SetThreadDesktop(handle as HDESK) }, 0);
            let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
            // An ordinary anchored window stays eligible for the taskbar and normal Z order.
            let ordinary =
                Plan::resolve(&WindowConfig::default().with_overlay_anchor(Default::default()))
                    .unwrap();
            #[allow(deprecated)]
            let normal = event_loop
                .create_window(WindowAttributes::default().with_visible(false))
                .unwrap();
            ordinary.prepare(&normal).unwrap();
            super::super::presentation::place(&normal, ordinary.anchor.unwrap(), true).unwrap();
            ordinary.set_visible(&normal, true).unwrap();
            let style = unsafe { GetWindowLongW(window_hwnd(&normal), GWL_EXSTYLE) } as u32;
            assert_eq!(style & (WS_EX_TOOLWINDOW | WS_EX_TOPMOST), 0);
            ordinary.set_visible(&normal, false).unwrap();

            let cfg = WindowConfig::default()
                .with_focusable(false)
                .with_decorations(false)
                .with_transparent(true)
                .with_presentation(crate::WindowPresentation::Overlay)
                .with_overlay_anchor(Default::default());
            let plan = Plan::resolve(&cfg).unwrap();
            #[allow(deprecated)]
            let win = event_loop
                .create_window(
                    WindowAttributes::default()
                        .with_visible(false)
                        .with_active(false)
                        .with_decorations(false)
                        .with_resizable(false)
                        .with_inner_size(winit::dpi::PhysicalSize::new(120, 60)),
                )
                .unwrap();
            plan.prepare(&win).unwrap();
            super::super::presentation::place(&win, plan.anchor.unwrap(), true).unwrap();
            let hwnd = window_hwnd(&win);
            let frame = Mutex::new(FrameBuffer {
                alpha: true,
                width: 120,
                height: 60,
                pixels: vec![0xff223344; 120 * 60],
            });
            let mut surface = LayeredSurface::default();
            assert!(!surface.present(hwnd, &frame, 121, 60).unwrap());
            assert!(surface.present(hwnd, &frame, 120, 60).unwrap());
            let dib = surface.0.as_ref().unwrap().bitmap;
            for _ in 0..3 {
                assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
                plan.set_visible(&win, true).unwrap();
                assert_ne!(unsafe { IsWindowVisible(hwnd) }, 0);
                assert_ne!(unsafe { GetForegroundWindow() }, hwnd);
                let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
                assert_ne!(style & WS_EX_TOOLWINDOW, 0);
                assert_ne!(style & WS_EX_TOPMOST, 0);
                assert_eq!(style & WS_EX_TRANSPARENT, 0);
                assert!(surface.present(hwnd, &frame, 120, 60).unwrap());
                assert_eq!(surface.0.as_ref().unwrap().bitmap, dib);
                plan.set_visible(&win, false).unwrap();
            }
            assert_eq!(unsafe { IsWindowVisible(hwnd) }, 0);
        })
        .join();
        unsafe {
            CloseDesktop(desktop);
        }
        result.unwrap();
    }

    #[test]
    fn dib_rejects_invalid_extents_and_checks_frame_size() {
        assert!(Bitmap::new(0, 1).is_err());
        assert!(Bitmap::new(u32::MAX, 2).is_err());
        let b = Bitmap::new(2, 1).unwrap();
        assert!(b.copy(&[0]).is_err());
        b.copy(&[0x80112233, 0]).unwrap();
        assert_eq!(unsafe { *b.bits }, 0x80112233);
    }
}
