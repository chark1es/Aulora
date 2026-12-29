//! Generates every Java class in the Android app and its device tests, the
//! matching Rust JNI declarations, and the shrinker's keep rules, all from one
//! table for each crate that needs some. JNI can call Java but cannot subclass it, so each stub only
//! forwards an Android callback to Rust.
//!
//! Every callback carries the session and screen that created it. Rust looks
//! both up and ignores a callback whose owner is gone. No pointer crosses JNI.
//!
//! To add a callback, add it to a table here and write the Rust function that
//! the generated declaration names. A missing or mistyped one won't compile.

mod androidx;
mod app;
mod device;
mod google;
mod render;
#[cfg(test)]
mod tests;
mod ui;

pub use app::APP;
pub use device::DEVICE;
pub use render::Source;
pub use ui::UI;

/// A Java type and the name of its Rust binding. Nested classes use `$`.
#[derive(Clone, Copy)]
struct Type(&'static str, &'static str);

const BOOLEAN: Type = Type("boolean", "jboolean");
const INT: Type = Type("int", "jint");
const LONG: Type = Type("long", "jlong");
const TEXT: Type = Type("java.lang.CharSequence", "JCharSequence");
const BUNDLE: Type = Type("android.os.Bundle", "Bundle");
const VIEW: Type = Type("android.view.View", "View");
const TOUCH: Type = Type("android.view.MotionEvent", "MotionEvent");
const GROUP: Type = Type("android.view.ViewGroup", "ViewGroup");

struct Param {
    ty: Type,
    name: &'static str,
    forward: bool,
}

/// An argument that Rust gets. For a constructor, one that the parent gets.
const fn pass(ty: Type, name: &'static str) -> Param {
    Param {
        ty,
        name,
        forward: true,
    }
}

/// An argument that Rust doesn't need. For a constructor, one that the class keeps.
const fn skip(ty: Type, name: &'static str) -> Param {
    Param {
        ty,
        name,
        forward: false,
    }
}

struct Method {
    /// Nothing for what only the class's own `fixed` Java calls.
    visibility: &'static str,
    returns: Option<Type>,
    name: &'static str,
    params: &'static [Param],
    /// Run the parent's method first.
    inherits: bool,
    /// Run it last, and give back what it answers. If Rust answers too, then with whether that
    /// was all, and the parent doesn't hear of it.
    watches: Option<Type>,
}

/// A callback that returns nothing.
const fn event(name: &'static str, params: &'static [Param]) -> Method {
    Method {
        visibility: "public",
        returns: None,
        name,
        params,
        inherits: false,
        watches: None,
    }
}

/// A callback that Rust answers.
const fn question(returns: Type, name: &'static str, params: &'static [Param]) -> Method {
    Method {
        visibility: "public",
        returns: Some(returns),
        name,
        params,
        inherits: false,
        watches: None,
    }
}

/// A protected step, such as in an activity's life, which its parent takes too.
const fn step(name: &'static str, params: &'static [Param]) -> Method {
    Method {
        visibility: "protected",
        returns: None,
        name,
        params,
        inherits: true,
        watches: None,
    }
}

/// Something that the parent decides once Rust has seen it.
const fn watch(answer: Type, name: &'static str, params: &'static [Param]) -> Method {
    Method {
        watches: Some(answer),
        ..event(name, params)
    }
}

/// The same, but nothing more happens if Rust says yes.
const fn guard(name: &'static str, params: &'static [Param]) -> Method {
    Method {
        watches: Some(BOOLEAN),
        ..question(BOOLEAN, name, params)
    }
}

/// What the `fixed` Java of a class asks Rust, by its native name. Android knows nothing of it.
const fn ask(returns: Type, name: &'static str, params: &'static [Param]) -> Method {
    Method {
        visibility: "",
        ..question(returns, name, params)
    }
}

struct Stub {
    class: &'static str,
    parent: Type,
    /// The parent's type arguments, with their brackets.
    generics: &'static str,
    interface: bool,
    /// What else the class can be used as.
    also: &'static [Type],
    /// Android constructs activities and services itself, so they number their
    /// own session and load the library.
    system: bool,
    /// What the constructor takes, after the session and screen if it calls back.
    takes: &'static [Param],
    methods: &'static [Method],
    /// Java that Rust never needs to see.
    fixed: &'static str,
    /// The module in `callbacks` with one function for each method.
    module: &'static str,
}

impl Stub {
    /// A class that never calls Rust doesn't need to know who made it.
    fn calls_back(&self) -> bool {
        !self.methods.is_empty()
    }

    /// Whether it compiles against the Android SDK alone.
    fn platform_only(&self) -> bool {
        let types = self.methods.iter().flat_map(|m| m.params).map(|p| p.ty);
        types
            .chain([self.parent])
            .all(|ty| !ty.0.starts_with("androidx.") && !ty.0.starts_with("com.google."))
    }
}

/// What most stubs have. `Stub { class, parent, .. LISTENER }` fills in the rest.
const LISTENER: Stub = Stub {
    class: "",
    parent: Type("", ""),
    generics: "",
    interface: true,
    also: &[],
    system: false,
    takes: &[],
    methods: &[],
    fixed: "",
    module: "",
};

/// A class that comes with the app rather than with Android. The shrinker would
/// rename or drop whatever only Rust calls, so its bindings and its keep rules
/// have to agree.
struct Library {
    ty: Type,
    is: &'static [Type],
    constructors: &'static [&'static [Param]],
    methods: &'static [Method],
    /// Those of the class itself.
    statics: &'static [Method],
    fields: &'static [Param],
}

/// A class whose members Rust doesn't call. `Library { ty, methods, .. NAMED }` adds some.
const NAMED: Library = Library {
    ty: Type("", ""),
    is: &[],
    constructors: &[],
    methods: &[],
    statics: &[],
    fields: &[],
};

/// One crate's Java classes, their bindings and their keep rules. The crate holds the
/// Rust functions that the classes call.
pub struct Bridge {
    /// The Java package.
    package: &'static str,
    stubs: &'static [Stub],
    libraries: &'static [Library],
}

/// Everything in one APK.
pub struct Apk {
    /// The native library with the Rust half of every bridge.
    library: &'static str,
    /// Each with the name of the file for its Rust declarations.
    bridges: &'static [(&'static str, &'static Bridge)],
}

const APKS: &[Apk] = &[
    Apk {
        library: "aulora_mobile_android",
        bridges: &[("ui.rs", &UI), ("app.rs", &APP)],
    },
    Apk {
        library: "device_tests",
        bridges: &[("device.rs", &DEVICE)],
    },
];

impl Apk {
    /// The APK whose Rust half is in `library`.
    pub fn for_library(library: &str) -> Option<&'static Self> {
        APKS.iter().find(|apk| apk.library == library)
    }
}
