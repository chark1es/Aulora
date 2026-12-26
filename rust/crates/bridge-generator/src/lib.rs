//! Generates every Java class in the Android spike and the matching Rust JNI
//! declarations from one table. JNI can call Java but cannot subclass it, so
//! each stub only forwards an Android callback to Rust.
//!
//! Every callback carries the session and screen that created it. Rust looks
//! both up and ignores a callback whose owner is gone. No pointer crosses JNI.

use std::fmt::Write;

pub const PACKAGE: &str = "dev.spwnd.aulora.rustspike";

/// A Java type and the name of its Rust binding. Nested classes use `$`.
#[derive(Clone, Copy)]
struct Type(&'static str, &'static str);

const BOOLEAN: Type = Type("boolean", "jboolean");
const INT: Type = Type("int", "jint");
const LONG: Type = Type("long", "jlong");
const TEXT: Type = Type("java.lang.CharSequence", "JCharSequence");
const BUNDLE: Type = Type("android.os.Bundle", "Bundle");
const VIEW: Type = Type("android.view.View", "View");
const GROUP: Type = Type("android.view.ViewGroup", "ViewGroup");
const PARENT: Type = Type("android.widget.AdapterView<?>", "");

struct Param {
    ty: Type,
    name: &'static str,
    forward: bool,
}

const fn pass(ty: Type, name: &'static str) -> Param {
    Param {
        ty,
        name,
        forward: true,
    }
}

const fn skip(ty: Type, name: &'static str) -> Param {
    Param {
        ty,
        name,
        forward: false,
    }
}

struct Method {
    visibility: &'static str,
    returns: Option<Type>,
    name: &'static str,
    params: &'static [Param],
}

struct Stub {
    class: &'static str,
    parent: Type,
    interface: bool,
    /// Android constructs activities itself, so they number their own session.
    activity: bool,
    methods: &'static [Method],
    /// Java with a constant answer that Rust never needs to see.
    fixed: &'static str,
}

const STUBS: &[Stub] = &[
    Stub {
        class: "SpikeActivity",
        parent: Type("android.app.Activity", "Activity"),
        interface: false,
        activity: true,
        methods: &[
            Method {
                visibility: "protected",
                returns: None,
                name: "onCreate",
                params: &[pass(BUNDLE, "state")],
            },
            Method {
                visibility: "protected",
                returns: None,
                name: "onPause",
                params: &[],
            },
            Method {
                visibility: "protected",
                returns: None,
                name: "onStop",
                params: &[],
            },
            Method {
                visibility: "protected",
                returns: None,
                name: "onSaveInstanceState",
                params: &[pass(BUNDLE, "state")],
            },
            Method {
                visibility: "protected",
                returns: None,
                name: "onDestroy",
                params: &[],
            },
        ],
        fixed: "",
    },
    Stub {
        class: "RowAdapter",
        parent: Type("android.widget.BaseAdapter", "BaseAdapter"),
        interface: false,
        activity: false,
        methods: &[
            Method {
                visibility: "public",
                returns: Some(INT),
                name: "getCount",
                params: &[],
            },
            Method {
                visibility: "public",
                returns: Some(VIEW),
                name: "getView",
                params: &[
                    pass(INT, "position"),
                    pass(VIEW, "recycled"),
                    pass(GROUP, "parent"),
                ],
            },
        ],
        fixed: "    @Override public Object getItem(int position) { return null; }\n    \
                @Override public long getItemId(int position) { return position; }\n",
    },
    Stub {
        class: "RowClickListener",
        parent: Type(
            "android.widget.AdapterView$OnItemClickListener",
            "OnItemClickListener",
        ),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: None,
            name: "onItemClick",
            params: &[
                skip(PARENT, "parent"),
                skip(VIEW, "row"),
                pass(INT, "position"),
                skip(LONG, "id"),
            ],
        }],
        fixed: "",
    },
    Stub {
        class: "ButtonListener",
        parent: Type("android.view.View$OnClickListener", "OnClickListener"),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: None,
            name: "onClick",
            params: &[pass(VIEW, "button")],
        }],
        fixed: "",
    },
    Stub {
        class: "SearchListener",
        parent: Type("android.text.TextWatcher", "TextWatcher"),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: None,
            name: "onTextChanged",
            params: &[
                pass(TEXT, "text"),
                skip(INT, "start"),
                skip(INT, "before"),
                skip(INT, "count"),
            ],
        }],
        fixed: "    @Override public void beforeTextChanged(CharSequence text, int start, int count, int after) {}\n    \
                @Override public void afterTextChanged(android.text.Editable text) {}\n",
    },
    Stub {
        class: "BackListener",
        parent: Type(
            "android.window.OnBackInvokedCallback",
            "OnBackInvokedCallback",
        ),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: None,
            name: "onBackInvoked",
            params: &[],
        }],
        fixed: "",
    },
    Stub {
        class: "ScrollListener",
        parent: Type(
            "android.widget.AbsListView$OnScrollListener",
            "OnScrollListener",
        ),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: None,
            name: "onScrollStateChanged",
            params: &[
                skip(Type("android.widget.AbsListView", ""), "list"),
                pass(INT, "state"),
            ],
        }],
        fixed: "    @Override public void onScroll(android.widget.AbsListView list, int first, int visible, int total) {}\n",
    },
    Stub {
        class: "LayoutListener",
        parent: Type(
            "android.view.ViewTreeObserver$OnGlobalLayoutListener",
            "OnGlobalLayoutListener",
        ),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: None,
            name: "onGlobalLayout",
            params: &[],
        }],
        fixed: "",
    },
    Stub {
        class: "CopyListener",
        parent: Type(
            "android.view.View$OnLongClickListener",
            "OnLongClickListener",
        ),
        interface: true,
        activity: false,
        methods: &[Method {
            visibility: "public",
            returns: Some(BOOLEAN),
            name: "onLongClick",
            params: &[pass(VIEW, "message")],
        }],
        fixed: "",
    },
    // Names the tap and the long press for TalkBack, which otherwise can't say
    // what they do.
    Stub {
        class: "MessageLabels",
        parent: Type(
            "android.view.View$AccessibilityDelegate",
            "AccessibilityDelegate",
        ),
        interface: false,
        activity: false,
        methods: &[],
        fixed: "    @Override public void onInitializeAccessibilityNodeInfo(android.view.View message, android.view.accessibility.AccessibilityNodeInfo info) {\n        \
                super.onInitializeAccessibilityNodeInfo(message, info);\n        \
                info.addAction(new android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction(\n            \
                android.view.accessibility.AccessibilityNodeInfo.ACTION_CLICK, \"Reply\"));\n        \
                info.addAction(new android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction(\n            \
                android.view.accessibility.AccessibilityNodeInfo.ACTION_LONG_CLICK, \"Copy message\"));\n    \
                }\n",
    },
];

/// `(file name, source)` for every class.
pub fn java(library: &str) -> Vec<(String, String)> {
    STUBS
        .iter()
        .map(|stub| (format!("{}.java", stub.class), java_class(stub, library)))
        .collect()
}

fn java_class(stub: &Stub, library: &str) -> String {
    let class = stub.class;
    let parent = stub.parent.0.replace('$', ".");
    let keyword = if stub.interface {
        "implements"
    } else {
        "extends"
    };
    let mut out = format!(
        "// Generated by aulora-bridge-generator. Do not edit.\npackage {PACKAGE};\n\n\
         public final class {class} {keyword} {parent} {{\n"
    );
    if stub.activity {
        let _ = write!(
            out,
            "    static {{ System.loadLibrary(\"{library}\"); }}\n    \
             private static long sessions;\n    \
             private final long session = ++sessions;\n"
        );
    } else {
        let _ = write!(
            out,
            "    private final long session;\n    private final int screen;\n    \
             public {class}(long session, int screen) {{ this.session = session; this.screen = screen; }}\n"
        );
    }
    out += stub.fixed;
    for method in stub.methods {
        let name = method.name;
        let visibility = method.visibility;
        let returns = method.returns.map_or("void", |ty| ty.0);
        let native = native_name(name);
        let declared = join(
            method
                .params
                .iter()
                .map(|p| format!("{} {}", p.ty.0, p.name)),
        );
        let forwarded = || method.params.iter().filter(|p| p.forward);
        let owner = if stub.activity {
            ["long session".into(), format!("{class} self")]
        } else {
            ["long session".into(), "int screen".into()]
        };
        let native_params = join(
            owner
                .into_iter()
                .chain(forwarded().map(|p| format!("{} {}", p.ty.0, p.name))),
        );
        let arguments = join(
            ["session", if stub.activity { "this" } else { "screen" }]
                .into_iter()
                .chain(forwarded().map(|p| p.name))
                .map(String::from),
        );
        let _ = writeln!(
            out,
            "\n    @Override {visibility} {returns} {name}({declared}) {{"
        );
        if stub.activity {
            let inherited = join(method.params.iter().map(|p| p.name.into()));
            let _ = writeln!(out, "        super.{name}({inherited});");
        }
        let give_back = if method.returns.is_some() {
            "return "
        } else {
            ""
        };
        let _ = write!(
            out,
            "        {give_back}{native}({arguments});\n    }}\n    \
             private static native {returns} {native}({native_params});\n"
        );
    }
    out + "}\n"
}

/// Bindings for the same classes. The including module must have the Android
/// bindings named in the table in scope, and a `callbacks` module holding one
/// function for each Android method. A missing or mistyped one won't compile.
pub fn rust() -> String {
    let mut out = String::from("// Generated by aulora-bridge-generator. Do not edit.\n");
    for stub in STUBS {
        let class = stub.class;
        let binding = stub.parent.1;
        let _ = write!(
            out,
            "\njni::bind_java_type! {{\n    pub {class} => \"{PACKAGE}.{class}\",\n    type_map = {{\n"
        );
        for Type(java, rust) in [BUNDLE, VIEW, GROUP, stub.parent] {
            let _ = writeln!(out, "        {rust} => \"{java}\",");
        }
        let _ = write!(out, "    }},\n    is_instance_of = {{ {binding} }},\n");
        if !stub.activity {
            out += "    constructors { fn new(session: jlong, screen: jint) },\n";
        }
        out += "    native_methods {\n";
        for method in stub.methods {
            let function = snake(method.name);
            let owner = if stub.activity {
                format!("owner: {class}")
            } else {
                "screen: jint".into()
            };
            let params = join(
                ["session: jlong".into(), owner].into_iter().chain(
                    method
                        .params
                        .iter()
                        .filter(|p| p.forward)
                        .map(|p| format!("{}: {}", p.name, p.ty.1)),
                ),
            );
            let returns = method
                .returns
                .map_or(String::new(), |ty| format!(" -> {}", ty.1));
            let _ = write!(
                out,
                "        static extern fn {function} {{\n            \
                 sig = ({params}){returns},\n            \
                 name = \"{}\",\n            \
                 fn = callbacks::{function},\n        }},\n",
                native_name(method.name)
            );
        }
        out += "    },\n}\n";
    }
    out
}

/// Only the manifest and JNI refer to these classes, and a shrinker sees neither.
pub fn keep_rules() -> String {
    STUBS
        .iter()
        .map(|stub| format!("-keep class {PACKAGE}.{} {{ *; }}\n", stub.class))
        .collect()
}

fn join(parts: impl Iterator<Item = String>) -> String {
    parts.collect::<Vec<_>>().join(", ")
}

fn native_name(method: &str) -> String {
    format!("native{}{}", method[..1].to_uppercase(), &method[1..])
}

fn snake(name: &str) -> String {
    name.chars().fold(String::new(), |mut out, c| {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listener_forwards_its_owner_and_only_the_wanted_arguments() {
        let java = java("spike");
        let (_, source) = java
            .iter()
            .find(|(name, _)| name == "RowClickListener.java")
            .unwrap();
        assert!(source.contains("implements android.widget.AdapterView.OnItemClickListener"));
        assert!(source.contains(
            "onItemClick(android.widget.AdapterView<?> parent, android.view.View row, int position, long id)"
        ));
        assert!(source.contains("nativeOnItemClick(session, screen, position);"));
        assert!(source.contains(
            "static native void nativeOnItemClick(long session, int screen, int position);"
        ));
        assert!(rust().contains("sig = (session: jlong, screen: jint, position: jint),"));
    }

    #[test]
    fn the_activity_calls_android_first_and_numbers_its_session() {
        let java = java("spike");
        let (_, source) = &java[0];
        assert!(source.contains("System.loadLibrary(\"spike\")"));
        assert!(source.contains("private final long session = ++sessions;"));
        assert!(
            source
                .contains("super.onCreate(state);\n        nativeOnCreate(session, this, state);")
        );
        assert!(source.contains("super.onPause();\n        nativeOnPause(session, this);"));
        assert!(source.contains("super.onStop();\n        nativeOnStop(session, this);"));
    }
}
