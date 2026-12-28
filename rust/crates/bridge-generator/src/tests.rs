use super::*;

const ALL: [&Bridge; 3] = [&UI, &APP, &DEVICE];

fn source(bridge: &Bridge, class: &str) -> String {
    let file = format!("/{class}.java");
    bridge
        .java("some_library")
        .into_iter()
        .find(|source| source.path.ends_with(&file))
        .unwrap()
        .text
}

#[test]
fn a_listener_forwards_its_owner_and_only_the_wanted_arguments() {
    let java = source(&UI, "ScrollListener");
    assert!(java.contains("nativeOnScrollStateChanged(session, screen, state);"));
    assert!(java.contains(
        "static native void nativeOnScrollStateChanged(long session, int screen, int state);"
    ));
    assert!(
        UI.rust()
            .contains("sig = (session: jlong, screen: jint, state: jint),")
    );
}

#[test]
fn the_activity_calls_android_first_and_numbers_its_session() {
    let java = source(&APP, "SpikeActivity");
    assert!(java.contains("System.loadLibrary(\"some_library\")"));
    assert!(java.contains("private final long session = ++sessions;"));
    assert!(java.contains("super.onCreate(state);\n        nativeOnCreate(session, this, state);"));
    assert!(java.contains("super.onPause();\n        nativeOnPause(session, this);"));
    assert!(java.contains("super.onStop();\n        nativeOnStop(session, this);"));
    // Android's own dump prints the whole view tree, message text included.
    assert!(!java.contains("super.dump("));
}

/// A page scrolls as Android has it scroll, and Rust only looks on.
#[test]
fn a_view_that_is_watched_still_decides() {
    let java = source(&UI, "PageScroll");
    assert!(java.contains(
        "public boolean dispatchTouchEvent(android.view.MotionEvent touch) {\n        \
         nativeDispatchTouchEvent(session, screen, touch);\n        \
         return super.dispatchTouchEvent(touch);\n    }"
    ));
    assert!(java.contains("native void nativeDispatchTouchEvent(long session, int screen, "));
    assert!(java.contains(
        "super.onScrollChanged(left, top, oldLeft, oldTop);\n        \
         nativeOnScrollChanged(session, screen, top, oldTop);"
    ));
    assert!(java.contains("PageScroll(long session, int screen, android.content.Context context)"));
    let rust = UI.rust();
    assert!(rust.contains("sig = (session: jlong, screen: jint, top: jint, old_top: jint),"));
    // The activity hears first whether a touch is for anybody.
    let java = source(&APP, "MainActivity");
    assert!(java.contains(
        "if (nativeDispatchTouchEvent(session, this, touch)) return true;\n        \
         return super.dispatchTouchEvent(touch);"
    ));
    assert!(java.contains("native boolean nativeDispatchTouchEvent(long session, "));
}

/// A list drops the rest of a touch that its screen has taken, unless the screen gets it.
#[test]
fn a_screen_gets_all_of_a_touch_that_it_takes() {
    let java = source(&UI, "SwipeListener");
    assert!(java.contains("return nativeOnInterceptTouchEvent(session, screen, touch);"));
    assert!(java.contains("        nativeOnTouchEvent(session, screen, touch);\n    }"));
    assert!(java.contains("onRequestDisallowInterceptTouchEvent(boolean disallow) {}"));
}

/// What only the class's own Java asks overrides nothing of Android's.
#[test]
fn a_field_for_a_message_asks_rust_before_android_pastes() {
    let java = source(&UI, "MessageField");
    assert!(java.contains(
        "\n    private static native boolean nativeHanded(long session, int screen, \
         android.content.ClipData clip, java.lang.Object leave);\n"
    ));
    assert!(!java.contains(" handed("));
    assert!(java.contains(
        "if (board != null && hand(board.getPrimaryClip(), null)) return true;\n        \
         }\n        return super.onTextContextMenuItem(item);"
    ));
    assert!(java.contains("getAutofillType() { return AUTOFILL_TYPE_NONE; }"));
    assert!(UI.rust().contains(
        "sig = (session: jlong, screen: jint, clip: ClipData, leave: JObject) -> jboolean,"
    ));
}

/// Android's player reads a file that only Rust has.
#[test]
fn a_file_answers_the_player_with_what_rust_says() {
    let java = source(&APP, "FileSource");
    assert!(java.contains("class FileSource extends android.media.MediaDataSource {"));
    assert!(java.contains(
        "public int readAt(long position, byte[] buffer, int offset, int size) {\n        \
         return nativeReadAt(session, screen, position, buffer, offset, size);"
    ));
    assert!(java.contains("return nativeGetSize(session, screen);"));
    assert!(
        APP.rust()
            .contains("buffer: jbyte[], offset: jint, size: jint) -> jint,")
    );
}

/// Rust finds an activity by its number alone.
#[test]
fn sessions_of_different_classes_never_share_a_number() {
    let first = |class| {
        let java = source(&APP, class);
        let line = java
            .lines()
            .find(|line| line.contains("static long sessions"));
        line.unwrap().trim().to_owned()
    };
    assert_eq!(first("SpikeActivity"), "private static long sessions;");
    assert_eq!(
        first("VoiceService"),
        "private static long sessions = 1L << 32;"
    );
    assert_eq!(
        first("MainActivity"),
        "private static long sessions = 2L << 32;"
    );
    assert_eq!(
        first("PushService"),
        "private static long sessions = 3L << 32;"
    );
    assert_eq!(
        first("NoticeReceiver"),
        "private static long sessions = 4L << 32;"
    );
    assert_eq!(
        first("UnifiedReceiver"),
        "private static long sessions = 5L << 32;"
    );
}

#[test]
fn an_adapter_subclass_answers_with_its_own_row_type() {
    let java = source(&UI, "RowAdapter");
    assert!(java.contains(
        "class RowAdapter extends androidx.recyclerview.widget.RecyclerView.Adapter<RowHolder> {"
    ));
    assert!(java.contains(
        "public dev.spwnd.aulora.ui.RowHolder onCreateViewHolder(android.view.ViewGroup parent, int kind) {\n        \
         return nativeOnCreateViewHolder(session, screen, parent);"
    ));
    let row = source(&UI, "RowHolder");
    assert!(row.contains("super(row);"));
    let labels = source(&UI, "Labels");
    assert!(labels.contains("super();") && labels.contains("this.hold = hold;"));
    // Neither calls back, so neither says who made it.
    assert!(!row.contains("session") && !labels.contains("session"));
    assert!(UI.rust().contains("fn new(row: View)"));
}

#[test]
fn only_classes_that_need_androidx_are_kept_apart() {
    for bridge in ALL {
        for source in bridge.java("some_library") {
            let apart = source.path.starts_with("java-androidx/");
            assert!(apart || source.path.starts_with("java/"));
            let needs = ["androidx.", "com.google."].map(|from| source.text.contains(from));
            assert_eq!(needs.contains(&true), apart, "{}", source.path);
        }
    }
}

/// Anything that Rust reaches by name in the APK has to survive the shrinker.
#[test]
fn the_shrinker_keeps_every_class_and_member_that_rust_names() {
    for bridge in ALL {
        let rules = bridge.keep_rules();
        for stub in bridge.stubs {
            let rule = format!(
                "-keep class {}.{} {{ <init>(...); native <methods>; }}",
                bridge.package, stub.class
            );
            assert!(rules.contains(&rule), "{rule}");
        }
        let rust = bridge.rust();
        for line in rust.lines() {
            let Some((_, java)) = line.split_once("=> \"") else {
                continue;
            };
            let java = java.trim_end_matches("\",");
            let comes_along = ["androidx.", "com.google.", bridge.package];
            if comes_along.iter().any(|from| java.starts_with(from)) {
                assert!(rules.contains(&format!("-keep class {java} {{")), "{java}");
            }
        }
    }
    // A member that a binding names has to be in the rule of its own class.
    for library in UI.libraries {
        let rules = UI.keep_rules();
        let start = format!("-keep class {} {{", library.ty.0);
        let (_, rule) = rules.split_once(&start).unwrap();
        let (rule, _) = rule.split_once("\n}").unwrap_or((rule, ""));
        let rust = UI.rust();
        let (_, binding) = rust
            .split_once(&format!("pub {} =>", library.ty.1))
            .unwrap();
        let (binding, _) = binding.split_once("\n}").unwrap();
        for part in binding.split("name = \"").skip(1) {
            let member = part.split('"').next().unwrap();
            let kept = [format!(" {member}("), format!(" {member};")];
            assert!(kept.iter().any(|k| rule.contains(k)), "{member}");
        }
    }
    let rules = UI.keep_rules();
    assert!(
        rules.contains("    void setAdapter(androidx.recyclerview.widget.RecyclerView$Adapter);\n")
    );
    assert!(rules.contains("    android.view.View itemView;\n"));
    assert!(rules.contains("    <init>(android.content.Context, int);\n"));
}

/// Two crates share the app's library, so the shrinker needs the rules of both.
#[test]
fn an_apk_has_every_file_of_each_of_its_bridges() {
    let files = Apk::for_library("aulora_mobile_android").unwrap().files();
    let text = |path: &str| {
        let file = files.iter().find(|file| file.path == path);
        &file.unwrap().text
    };
    let activity = text("java/dev/spwnd/aulora/SpikeActivity.java");
    assert!(activity.contains("System.loadLibrary(\"aulora_mobile_android\")"));
    assert!(text("java/dev/spwnd/aulora/ui/ButtonListener.java").contains("onClick"));
    assert_eq!(*text("ui.rs"), UI.rust());
    assert_eq!(*text("app.rs"), APP.rust());
    assert!(text("keep.pro").ends_with(&(UI.keep_rules() + &APP.keep_rules())));

    let device = Apk::for_library("device_tests").unwrap().files();
    assert!(device.iter().any(|file| file.path == "device.rs"));
    assert!(Apk::for_library("other").is_none());
}
