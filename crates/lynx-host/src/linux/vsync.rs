#[cfg(not(feature = "static-link"))]
use super::LynxDylib;
use super::{EventLoopProxy, LinuxEvent, LynxViewBuilderOpaque, monotonic_now_nanos};
use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type Monitor = *mut c_void;
type Signal = unsafe extern "C" fn(*mut c_void, i64, i64);
type RequestFn = unsafe extern "C" fn(Monitor, Signal, *mut c_void);
type Finalizer = unsafe extern "C" fn(Monitor, *mut c_void);

struct Api {
    create: unsafe extern "C" fn(*mut c_void, Finalizer) -> Monitor,
    data: unsafe extern "C" fn(Monitor) -> *mut c_void,
    bind: unsafe extern "C" fn(Monitor, RequestFn),
    set: unsafe extern "C" fn(*mut LynxViewBuilderOpaque, Monitor),
}

static API: OnceLock<Api> = OnceLock::new();

#[cfg(not(feature = "static-link"))]
pub(super) fn load(handle: *mut c_void) -> Option<()> {
    // As with the renderer callbacks, the SDK stays loaded for the process lifetime.
    let api = unsafe {
        Api {
            create: LynxDylib::try_load_symbol(handle, "lynx_vsync_monitor_create_with_finalizer")?,
            data: LynxDylib::try_load_symbol(handle, "lynx_vsync_monitor_get_user_data")?,
            bind: LynxDylib::try_load_symbol(handle, "lynx_vsync_monitor_bind_request_vsync_func")?,
            set: LynxDylib::try_load_symbol(handle, "lynx_view_builder_set_custom_vsync_monitor")?,
        }
    };
    let _ = API.set(api);
    Some(())
}

#[cfg(feature = "static-link")]
pub(super) fn load_static() {
    unsafe extern "C" {
        fn lynx_vsync_monitor_create_with_finalizer(
            user_data: *mut c_void,
            finalizer: Finalizer,
        ) -> Monitor;
        fn lynx_vsync_monitor_get_user_data(monitor: Monitor) -> *mut c_void;
        fn lynx_vsync_monitor_bind_request_vsync_func(monitor: Monitor, request: RequestFn);
        fn lynx_view_builder_set_custom_vsync_monitor(
            builder: *mut LynxViewBuilderOpaque,
            monitor: Monitor,
        );
    }

    let _ = API.set(Api {
        create: lynx_vsync_monitor_create_with_finalizer,
        data: lynx_vsync_monitor_get_user_data,
        bind: lynx_vsync_monitor_bind_request_vsync_func,
        set: lynx_view_builder_set_custom_vsync_monitor,
    });
}

struct Context {
    id: u64,
    proxy: EventLoopProxy<LinuxEvent>,
}

unsafe extern "C" fn finalize(_: Monitor, data: *mut c_void) {
    drop(unsafe { Box::from_raw(data.cast::<Context>()) });
}

unsafe extern "C" fn request(monitor: Monitor, signal: Signal, token: *mut c_void) {
    let Some(api) = API.get() else { return };
    let ctx = unsafe { &*(api.data)(monitor).cast::<Context>() };
    // LynxVSyncMonitor passes an integer request ID, and invalidates it on teardown.
    let request = Request {
        signal,
        token: token as usize,
    };
    let _ = ctx.proxy.send_event(LinuxEvent::Vsync(ctx.id, request));
}

pub(super) fn attach(
    builder: *mut LynxViewBuilderOpaque,
    id: u64,
    proxy: &EventLoopProxy<LinuxEvent>,
) {
    let Some(api) = API.get() else { return };
    let data = Box::into_raw(Box::new(Context {
        id,
        proxy: proxy.clone(),
    }))
    .cast();
    unsafe {
        let monitor = (api.create)(data, finalize);
        if monitor.is_null() {
            // Lite SDKs decline ownership and keep their built-in clock.
            finalize(monitor, data);
            return;
        }
        (api.bind)(monitor, request);
        (api.set)(builder, monitor);
    }
}

#[derive(Debug)]
pub(crate) struct Request {
    signal: Signal,
    token: usize,
}

#[derive(Default)]
pub(super) struct FrameClock {
    fixed_rate: Option<u32>,
    pending: Option<(Instant, Request)>,
    last: Option<Instant>,
    period: Duration,
}

fn period(rate_millihertz: Option<u32>) -> Duration {
    let rate = rate_millihertz
        .filter(|r| (1_000..=1_000_000).contains(r))
        .unwrap_or(60_000);
    Duration::from_nanos(1_000_000_000_000_u64.div_ceil(rate as u64))
}

impl FrameClock {
    pub(super) fn new(target_fps: Option<std::num::NonZeroU16>) -> Self {
        Self {
            fixed_rate: target_fps.map(|fps| u32::from(fps.get()).min(1000) * 1000),
            ..Self::default()
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|(deadline, _)| *deadline)
    }

    pub(super) fn request(&mut self, request: Request, rate: Option<u32>) {
        self.period = period(self.fixed_rate.or(rate));
        // The SDK coalesces all consumers into one outstanding request per view.
        let deadline = self
            .last
            .map_or_else(Instant::now, |last| last + self.period);
        self.pending = Some((deadline, request));
    }

    pub(super) fn tick(&mut self, redraw: bool) {
        let Some(deadline) = self.deadline() else {
            return;
        };
        let now = Instant::now();
        // A faster display must not pull a fixed-rate animation ahead of schedule.
        let redraw = redraw && self.fixed_rate.is_none();
        // Wayland frame callbacks arrive via winit or layer-shell. Other redraws (resize,
        // expose) can arrive in bursts. Keep a timer for frames without a commit.
        if now < deadline && (!redraw || deadline - now > self.period / 4) {
            return;
        }
        let (_, request) = self.pending.take().unwrap();
        self.last = Some(
            if !redraw && now.duration_since(deadline) < self.period / 2 {
                deadline
            } else {
                now
            },
        );
        let start = monotonic_now_nanos() as i64;
        unsafe {
            (request.signal)(
                request.token as *mut c_void,
                start,
                start + self.period.as_nanos() as i64,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn refresh_period_preserves_fractional_rates_and_defaults_to_60_hz() {
        for rate in [59_997, 60_000, 90_000, 120_000, 144_050, 165_000, 240_000] {
            let nanos = period(Some(rate)).as_nanos();
            assert!((nanos * rate as u128 - 1_000_000_000_000) < rate as u128);
        }
        for rate in [None, Some(0), Some(u32::MAX)] {
            assert_eq!(period(rate), period(Some(60_000)));
        }
    }

    #[test]
    fn fixed_clocks_ignore_the_monitor_and_each_other() {
        unsafe extern "C" fn signal(_: *mut c_void, _: i64, _: i64) {}
        let mut slow = FrameClock::new(std::num::NonZeroU16::new(60));
        let mut fast = FrameClock::new(std::num::NonZeroU16::new(144));
        for rate in [Some(60_000), Some(144_050), None] {
            slow.request(Request { signal, token: 1 }, rate);
            fast.request(Request { signal, token: 2 }, rate);
            assert_eq!(slow.period, period(Some(60_000)));
            assert_eq!(fast.period, period(Some(144_000)));
        }
    }

    #[test]
    fn monitor_change_updates_next_deadline_and_idle_clock_stops() {
        static PERIOD_NS: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn signal(_: *mut c_void, start: i64, target: i64) {
            PERIOD_NS.store((target - start) as usize, Ordering::Relaxed);
        }
        let mut clock = FrameClock::default();
        clock.request(Request { signal, token: 1 }, Some(60_000));
        clock.tick(false);
        assert_eq!(clock.deadline(), None);
        assert_eq!(PERIOD_NS.load(Ordering::Relaxed), 16_666_667);
        let last = clock.last.unwrap();
        clock.request(Request { signal, token: 2 }, Some(144_050));
        assert_eq!(
            clock.deadline(),
            Some(last + Duration::from_nanos(6_942_035))
        );
    }
}
