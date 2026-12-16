//! Export the private marker + DXGI ETL with unconverted QPC timestamps.
//! This intermediate file contains process identifiers and must stay local.
#[cfg(not(windows))]
fn main() {
    eprintln!("ETL export requires Windows");
}

#[cfg(windows)]
fn main() {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::System::Diagnostics::Etw::*,
        core::{GUID, PWSTR},
    };

    unsafe extern "system" fn record(event: *mut EVENT_RECORD) {
        // SAFETY: ProcessTrace lends the event and payload during this callback.
        let event = unsafe { &*event };
        let h = &event.EventHeader;
        let (pid, tid, t) = (h.ProcessId, h.ThreadId, h.TimeStamp);
        if h.ProviderId == GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9)
            && h.EventDescriptor.Id == 42
        {
            println!("{pid},{tid},{t},start");
        } else if h.ProviderId == GUID::from_u128(0xa0102026_7ea4_49e3_b77c_f015aaeb7091)
            && event.UserDataLength > 0
        {
            // EventWriteString stores a NUL-terminated UTF-16 payload.
            let bytes = unsafe {
                std::slice::from_raw_parts(event.UserData.cast::<u8>(), event.UserDataLength.into())
            };
            let words: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            let message = String::from_utf16_lossy(&words);
            println!("{pid},{tid},{t},{}", message.trim_end_matches('\0'));
        }
    }

    let mut path: Vec<_> = std::env::args_os()
        .nth(1)
        .expect("usage: etw FILE.etl")
        .encode_wide()
        .chain([0])
        .collect();
    let mut log = EVENT_TRACE_LOGFILEW {
        LogFileName: PWSTR(path.as_mut_ptr()),
        Anonymous1: EVENT_TRACE_LOGFILEW_0 {
            ProcessTraceMode: PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP,
        },
        Anonymous2: EVENT_TRACE_LOGFILEW_1 {
            EventRecordCallback: Some(record),
        },
        ..Default::default()
    };
    // SAFETY: path, callback and log remain valid through CloseTrace.
    unsafe {
        let handle = OpenTraceW(&mut log);
        assert_ne!(handle.Value, u64::MAX, "OpenTraceW failed");
        let result = ProcessTrace(&[handle], None, None);
        CloseTrace(handle).ok().unwrap();
        result.ok().unwrap();
        let header = log.LogfileHeader;
        assert_eq!(header.ReservedFlags & 3, 1, "ETL clock must be QPC");
        assert_eq!(
            header.BuffersLost | header.Anonymous2.Anonymous.EventsLost | log.EventsLost,
            0,
            "ETL loss"
        );
        println!("complete,{}", header.PerfFreq);
    }
}
