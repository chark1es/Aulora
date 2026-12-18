DIAGNOSTICS = ("GPU test adapter\nviewport 1440x900, scale 1\nwindow=1 surface_generation=1\n"
               "2026-12-16 10:00:00 INFO initialized renderer\n")


def record_cases(summary):
    short_count = "300s · 4 app render samples · p95 1 ms"
    spaces = ("\t\v\f\r\x1c\x1d\x1e\x1f \x85\xa0\u1680\u2028\u2029\u202f\u205f\u3000"
              + "".join(map(chr, range(0x2000, 0x200b))))
    return {
        "valid": (summary, summary.replace("1.000", "1"),
                  "300s · 18001 app render samples · p95 1.000 ms"),
        "windows": ("qpc,42,100,10000000,16666667", "dxgi,1,2,3"),
        "feedback": ("discard,0", "present,0,11000000,0,16666667", "flags,0,7", "output,0,3",
                     "presentation clock 1", "wp_presentation version 2"),
        "malformed": (
            "build,debug_assertions=", "build,debug_assertions=2", "BUILD,debug_assertions=0",
            "present,broken", "0,1,2,3", "qpc,42", "DXGI,bad", "dxgi,bad", "frame,",
            "  600,1,123,4", "600,1,1000,,,,,10,601,1,1", " frame,render_ms,present_ns,refresh_index",
            "render,0,junk", "render,1,2,3", "render", "capture-start,abc", "capture-start,12,34",
            "submit,1,1.5", "render ,1,junk", "render 0,garbage", "submit;0;abc", "capture-start 12",
            "dxgi 1,2,3", "qpc 42,100,10000000,16666667", "  presentation clock 0",
            "\tPRESENTATION CLOCK 4", " wp_presentation version 1", " FLAGS,0,0", " OUTPUT,0,4",
            "  capture-error,failed", " Capture-Start,0", "present", " Present ,2,42",
            "render,+0,1", "submit,+0,10999000", "capture-start,+3000000", "flags,+0,7",
            "output,0,+3", "presentation clock +1", "wp_presentation version +2", "discard,+0",
            "present,0,11000000,+0,16666667", "dxgi,+1,2,3", "qpc,+42,100,10000000,16666667",
            "discard,00", "qpc,4294967296,100,10000000,16666667", "dxgi,1,2,18446744073709551616",
            *(f"{value},1,2,3" for value in ("+0", "00", "１", "1__0", "1e0", str(2**64))),
            *(f"render,0,{value}" for value in ("1e0", "1.", ".5", "+1", "1__0", "01", "１", "١.٠")),
            *(f"render,4,1{sep}GPU adapter" for sep in ("\x1c", "\x85", "\u2028", "\r")),
            *(variant for raw in ("render,4,1", "submit,4,50000", "capture-start,12", "dxgi,1,2,3",
                                  "qpc,42,100,10000000,16666667", "capture-error,bad", "discard,0")
              for variant in (" " + raw, "\t" + raw, raw.upper())),
            "10s\ttruncated", "300s\u2003· 4", "10s ", "300s", "10s\x1c· 4",
            "10 s · 4", "300s· 4", "10s·truncated", "foo app\x1crender samples",
            "300s· 18001 app\trender samples · p95 1.000 ms",
            "300 s · 5 app  render  samples · p95 1 ms",
            "10\u00a0S· 4", "300\t \u00a0s", "extra APP\u00a0RENDER\t SAMPLES",
            "extra app  render  samples", "10s · 596 garbage", "10s · 596",
            "10s · 596 app render samples", "300s\t· 18000 app render",
            "10s\u2003· 596 app render", "10s", " 10s · 596",
            "300s · 4 app render samples · p95 1..3 ms",
            " " + short_count, "\t" + short_count, short_count.upper(),
            " " + summary, "\t" + summary, summary.upper(), summary + " ", summary + " extra",
            summary.replace("596", "+596"), summary.replace("596", "0596"), summary.replace("596", str(2**64)),
            summary.replace("10s", "010s"), summary.replace(" · ", "  · "),
            *(summary.replace("1.000", value) for value in
              ("NaN", "inf", "1e0", "+1", "-1", "1.", ".1", "1..0", "9" * 400)),
            *(f"{s}10{s}S{s}truncated" for s in spaces),
            "\x1cReNdEr,0,1", "\u2003SUBMIT,0,1", "\x1fCapture-Start,0", " Capture-Error,bad",
        ),
        "diagnostic": (*DIAGNOSTICS.rstrip().split("\n"), "app render sampleẞ", "10ſ·truncated",
                       "ſubmit,0,1", "10sometime", "10s\u200b· 4", "app\u200brender samples"),
    }
