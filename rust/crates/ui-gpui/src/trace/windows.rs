//! ETW + PresentMon own terminal outcomes. Optional display statistics
//! are sparse cross-checks only, never a map from calls to displayed frames.
use std::ffi::c_void;
use windows::{
    Win32::System::Diagnostics::Etw::{
        EventRegister, EventUnregister, EventWriteString, REGHANDLE,
    },
    Win32::{
        Graphics::{
            Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo},
            Dxgi::{DXGI_FRAME_STATISTICS, IDXGISwapChain1},
        },
        System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    },
    core::{GUID, HSTRING, Interface},
};

fn counter() -> Option<i64> {
    let mut ticks = 0;
    // SAFETY: QPC writes one i64.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    unsafe { QueryPerformanceCounter(&mut ticks).ok()? };
    Some(ticks)
}

pub struct Presentation {
    provider: REGHANDLE,
    epoch: i64,
    frequency: i64,
    cross_check: bool,
    chain: Option<IDXGISwapChain1>,
}
impl Presentation {
    pub fn new(_: &gpui::Window) -> Option<Self> {
        let mut frequency = 0;
        let mut timing = DWM_TIMING_INFO {
            cbSize: size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY: DWM requires a null HWND and a sized output structure.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            QueryPerformanceFrequency(&mut frequency).ok()?;
            DwmGetCompositionTimingInfo(Default::default(), &mut timing).ok()?;
        }
        let rate = timing.rateRefresh;
        if rate.uiNumerator == 0 || rate.uiDenominator == 0 {
            return None;
        }
        let epoch = counter()?;
        let mut provider = REGHANDLE::default();
        let guid = GUID::from_u128(0xa0102026_7ea4_49e3_b77c_f015aaeb7091);
        // SAFETY: output handle lives until Drop. No callbacks registered.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        if unsafe { EventRegister(&guid, None, None, &mut provider) } != 0 {
            return None;
        }
        let period =
            (1e9 * f64::from(rate.uiDenominator) / f64::from(rate.uiNumerator)).round() as u64;
        eprintln!("qpc,{},{epoch},{frequency},{period}", std::process::id());
        Some(Self {
            provider,
            epoch,
            frequency,
            chain: None,
            // Enable optional display statistics.
            // nosemgrep: rust.lang.security.args.args
            cross_check: std::env::args().any(|s| s == "--dxgi-check"),
        })
    }
    fn marker(&self, id: usize, raw: *mut c_void, phase: u32) {
        // The ETW envelope supplies PID, TID and timestamp. Keep addresses in
        // the local capture only. Phase 0 begins Present, 1/2 end it.
        let message = HSTRING::from(format!("frame={id} chain={raw:p} phase={phase}"));
        // SAFETY: message and the registered provider outlive this call.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        if unsafe { EventWriteString(self.provider, 4, 0, &message) } != 0 {
            eprintln!("capture-error,ETW marker,{id}");
        }
    }
    fn ns(&self, ticks: i64) -> i128 {
        i128::from(ticks - self.epoch) * 1_000_000_000 / i128::from(self.frequency)
    }
    pub fn elapsed_ns(&self) -> u64 {
        self.ns(counter().expect("capture-error,QPC unavailable")) as u64
    }
    pub fn poll(&mut self) {
        if !self.cross_check {
            return;
        }
        let Some(chain) = &self.chain else {
            return;
        };
        let mut stats = DXGI_FRAME_STATISTICS::default();
        // SAFETY: DXGI polls the retained chain on its renderer thread with live output storage after DWM flush.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let result = unsafe { DwmFlush().and_then(|()| chain.GetFrameStatistics(&mut stats)) };
        if let Err(e) = result {
            eprintln!("capture-error,DXGI cross-check,{e}");
            return;
        }
        eprintln!(
            "dxgi,{},{},{}",
            stats.PresentCount, stats.PresentRefreshCount, stats.SyncQPCTime
        );
    }
}

impl Drop for Presentation {
    fn drop(&mut self) {
        // SAFETY: ETW requires unregistering the provider, and this instance owns the handle until drop.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            EventUnregister(self.provider);
        }
    }
}

// SAFETY: the qualified D3D11 renderer lends the exact IDXGISwapChain1
// immediately before and after Present. Clone it only for the drain polls.
#[unsafe(no_mangle)]
unsafe extern "C" fn aulora_present(raw: *mut c_void, phase: u32) {
    super::with_capture(|capture| {
        let Some(id) = super::FRAME.get() else {
            return;
        };
        // SAFETY: The renderer lends this live IDXGISwapChain1 for the duration of the Present callback.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let Some(chain) = (unsafe { IDXGISwapChain1::from_raw_borrowed(&raw) }) else {
            return;
        };
        if capture.chain.get_or_insert_with(|| chain.clone()).as_raw() != raw {
            eprintln!("capture-error,swap chain changed");
            return;
        }
        if phase == 0 {
            let Some(ticks) = counter() else {
                eprintln!("capture-error,QPC,{id}");
                return;
            };
            eprintln!("submit,{id},{}", capture.ns(ticks));
            capture.marker(id, raw, phase);
            return;
        }
        capture.marker(id, raw, phase);
        super::FRAME.take();
        if phase != 1 {
            eprintln!("capture-error,Present failed,{id}");
        }
    });
}
