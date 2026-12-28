use super::*;

fn source(bridge: &Bridge, class: &str) -> String {
    let file = format!("/{class}.java");
    bridge
        .java()
        .into_iter()
        .find(|source| source.path.ends_with(&file))
        .unwrap()
        .text
}

#[test]
fn a_listener_forwards_its_owner_and_only_the_wanted_arguments() {
    let java = source(&APP, "ScrollListener");
    assert!(java.contains("nativeOnScrollStateChanged(session, screen, state);"));
    assert!(java.contains(
        "static native void nativeOnScrollStateChanged(long session, int screen, int state);"
    ));
    assert!(
        APP.rust()
            .contains("sig = (session: jlong, screen: jint, state: jint),")
    );
}

#[test]
fn the_activity_calls_android_first_and_numbers_its_session() {
    let java = source(&APP, "SpikeActivity");
    assert!(java.contains("System.loadLibrary(\"aulora_mobile_android\")"));
    assert!(java.contains("private final long session = ++sessions;"));
    assert!(java.contains("super.onCreate(state);\n        nativeOnCreate(session, this, state);"));
    assert!(java.contains("super.onPause();\n        nativeOnPause(session, this);"));
    assert!(java.contains("super.onStop();\n        nativeOnStop(session, this);"));
    // Android's own dump prints the whole view tree, message text included.
    assert!(!java.contains("super.dump("));
}

#[test]
fn an_adapter_subclass_answers_with_its_own_row_type() {
    let java = source(&APP, "RowAdapter");
    assert!(java.contains(
        "class RowAdapter extends androidx.recyclerview.widget.RecyclerView.Adapter<RowHolder> {"
    ));
    assert!(java.contains(
        "public dev.spwnd.aulora.rustspike.RowHolder onCreateViewHolder(android.view.ViewGroup parent, int kind) {\n        \
         return nativeOnCreateViewHolder(session, screen, parent);"
    ));
    let row = source(&APP, "RowHolder");
    assert!(row.contains("super(row);"));
    let labels = source(&APP, "Labels");
    assert!(labels.contains("super();") && labels.contains("this.hold = hold;"));
    // Neither calls back, so neither says who made it.
    assert!(!row.contains("session") && !labels.contains("session"));
    assert!(APP.rust().contains("fn new(row: View)"));
}

#[test]
fn only_classes_that_need_androidx_are_kept_apart() {
    for bridge in [&APP, &DEVICE] {
        for source in bridge.java() {
            let apart = source.path.starts_with("java-androidx/");
            assert!(apart || source.path.starts_with("java/"));
            assert_eq!(source.text.contains("androidx."), apart, "{}", source.path);
        }
    }
}

/// Anything that Rust reaches by name in the APK has to survive the shrinker.
#[test]
fn the_shrinker_keeps_every_class_and_member_that_rust_names() {
    for bridge in [&APP, &DEVICE] {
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
            if java.starts_with("androidx.") || java.starts_with(bridge.package) {
                assert!(rules.contains(&format!("-keep class {java} {{")), "{java}");
            }
        }
    }
    let rules = APP.keep_rules();
    assert!(
        rules.contains("    void setAdapter(androidx.recyclerview.widget.RecyclerView$Adapter);\n")
    );
    assert!(rules.contains("    android.view.View itemView;\n"));
    assert!(rules.contains("    <init>(android.content.Context, int);\n"));
}

#[test]
fn a_library_name_selects_its_bridge() {
    for bridge in [&APP, &DEVICE] {
        let found = Bridge::for_library(bridge.library).unwrap();
        assert_eq!(found.package, bridge.package);
    }
    assert!(Bridge::for_library("other").is_none());
}
