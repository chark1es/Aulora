//! Export the private marker + DXGI ETL with unconverted QPC timestamps.
//! This intermediate file contains process identifiers and must stay local.

#[cfg(any(windows, test))]
fn decode_marker(bytes: &[u8]) -> Option<String> {
    // EventWriteString includes one terminating UTF-16 NUL.
    let (words, []) = bytes.as_chunks::<2>() else {
        return None;
    };
    let words: Vec<_> = words.iter().copied().map(u16::from_le_bytes).collect();
    let message = String::from_utf16(words.strip_suffix(&[0])?).ok()?;
    let (frame, rest) = message.strip_prefix("frame=")?.split_once(" chain=0x")?;
    let (chain, phase) = rest.split_once(" phase=")?;
    let frame = frame.parse::<usize>().ok()?;
    let chain = usize::from_str_radix(chain, 16).ok()?;
    // Match Presentation::marker exactly, including canonical integer spelling.
    (matches!(phase, "0" | "1" | "2")
        && message == format!("frame={frame} chain={chain:#x} phase={phase}"))
    .then_some(message)
}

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
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        let event = unsafe { &*event };
        let h = &event.EventHeader;
        let (pid, tid, t) = (h.ProcessId, h.ThreadId, h.TimeStamp);
        if h.ProviderId == GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9)
            && h.EventDescriptor.Id == 42
        {
            println!("{pid},{tid},{t},start");
        } else if h.ProviderId == GUID::from_u128(0xa0102026_7ea4_49e3_b77c_f015aaeb7091) {
            let bytes = if event.UserData.is_null() {
                &[][..]
            } else {
                // SAFETY: ProcessTrace lends UserDataLength bytes for this event.
                // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
                unsafe {
                    std::slice::from_raw_parts(
                        event.UserData.cast::<u8>(),
                        event.UserDataLength.into(),
                    )
                }
            };
            let Some(message) = decode_marker(bytes) else {
                eprintln!("capture-error,invalid ETW marker");
                std::process::exit(1);
            };
            println!("{pid},{tid},{t},{message}");
        }
    }

    // Open a local trace by its terminated UTF-16 filename.
    // nosemgrep: rust.lang.security.args-os.args-os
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
    // SAFETY: ETW reads the trace synchronously with a live path, callback and log through CloseTrace.
    // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
    let events_lost = unsafe {
        let handle = OpenTraceW(&mut log);
        assert_ne!(handle.Value, u64::MAX, "OpenTraceW failed");
        let result = ProcessTrace(&[handle], None, None);
        CloseTrace(handle).ok().unwrap();
        result.ok().unwrap();
        // The completed ETL header exposes the loss counter through its union.
        log.LogfileHeader.Anonymous2.Anonymous.EventsLost
    };
    let header = log.LogfileHeader;
    assert_eq!(header.ReservedFlags & 3, 1, "ETL clock must be QPC");
    assert_eq!(
        header.BuffersLost | events_lost | log.EventsLost,
        0,
        "ETL loss"
    );
    println!("complete,{}", header.PerfFreq);
}

#[test]
fn only_export_canonical_markers() {
    let encode = |s: &str| {
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    for phase in 0..=2 {
        let marker = format!("frame=42 chain=0xabc phase={phase}");
        assert_eq!(decode_marker(&encode(&format!("{marker}\0"))), Some(marker));
    }
    for invalid in [
        "",
        "start",
        "frame=0 chain=0xabc phase=0,extra",
        "frame=0 chain=0xabc phase=0\"",
        "frame=0 chain=0xabc phase=0\r\n42,15,202,start",
        "frame=00 chain=0xabc phase=0",
        "frame=0 chain=0xAbc phase=0",
        "frame=0 chain=0xabc phase=3",
        "frame=0 chain=0xabc phase=1\0",
    ] {
        assert_eq!(decode_marker(&encode(&format!("{invalid}\0"))), None);
    }
    let mut bytes = encode("frame=0 chain=0xabc phase=1");
    assert_eq!(decode_marker(&bytes), None);
    bytes.extend([0, 0, 1]);
    assert_eq!(decode_marker(&bytes), None);
}
