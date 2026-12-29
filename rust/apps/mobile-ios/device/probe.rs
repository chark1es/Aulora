//! The smallest app that uses the real keychain code. It shows that an app which is only
//! signed ad hoc has a keychain in the simulator, and gives the checks a window to look at. Two
//! things in that nobody can use, and no text grows with the letters that someone has chosen.
//! So an audit has something to find, and `prove.sh` knows what.

#[cfg(target_os = "ios")]
fn main() {
    ios::run();
}

#[cfg(not(target_os = "ios"))]
fn main() {}

#[cfg(target_os = "ios")]
mod ios {
    #[cfg(feature = "trial")]
    use std::cell::Cell;
    use std::cell::OnceCell;

    use aulora_mobile_ios::{keychain::Keychain, vault::Item as _};
    use aulora_ui_uikit::input;
    #[cfg(feature = "trial")]
    use aulora_ui_uikit::{
        deck::{Deck, Stack},
        turn,
    };
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::{AnyObject, NSObjectProtocol};
    use objc2::{
        ClassType as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, ns_string};
    use objc2_ui_kit::{
        UIApplication, UIApplicationDelegate, UIButton, UIColor, UIKeyboardType, UILabel,
        UIResponder, UITextField, UITextView, UIView, UIViewController, UIWindow,
    };

    /// What an earlier start wrote, and whether this one could write.
    fn keychain() -> String {
        let was = match Keychain.read() {
            Ok(Some(data)) => String::from_utf8_lossy(&data).into_owned(),
            Ok(None) => "nothing".into(),
            Err(_) => "refused".into(),
        };
        let wrote = Keychain.write(b"proof");
        format!("keychain: was {was}, wrote {wrote}")
    }

    /// Whether a field really takes what it is told. The checks look for “Ready”.
    fn fields(mtm: MainThreadMarker) -> &'static NSString {
        let field = UITextField::new(mtm);
        input::set_keyboard(&field, UIKeyboardType::EmailAddress);
        input::set_secret(&field, true);
        input::end_composition(&field);
        let keyboard = input::keyboard(&field) == Some(UIKeyboardType::EmailAddress);
        // The field for messages is another class. The first sign counts twice in UTF-16.
        let area = UITextView::new(mtm);
        area.setText(Some(ns_string!("😀 hello")));
        input::set_caret(&area, 3);
        if input::caret(&area) != Some(3) {
            ns_string!("A text view has its caret somewhere else")
        } else if keyboard && input::is_secret(&field) == Some(true) {
            ns_string!("Ready")
        } else {
            ns_string!("A text field forgets what it is told")
        }
    }

    pub fn run() {
        let said = keychain();
        println!("{said}");
        // For the script, which reads this and starts the app again.
        if std::env::var_os("AULORA_ONCE").is_some() {
            return;
        }
        let mtm = MainThreadMarker::new().expect("main runs on the main thread");
        let delegate = NSString::from_class(Delegate::class());
        UIApplication::main(None, Some(&delegate), mtm);
    }

    #[cfg(feature = "trial")]
    thread_local! {
        static STACK: OnceCell<Retained<Stack>> = const { OnceCell::new() };
        static SLIDES: Cell<bool> = const { Cell::new(false) };
    }

    /// Several times another page before anybody sees the first one, as after a start that goes on
    /// where someone was. The last one has to be there at once, and nothing may slide.
    #[cfg(feature = "trial")]
    fn pages(mtm: MainThreadMarker) -> Retained<UIWindow> {
        /// How often it looks, and after how many milliseconds each time.
        const LOOKS: (u64, u64) = (40, 50);
        fn settled(_: u64, _: usize) {}
        fn look(left: u64) {
            let Some(stack) = STACK.with(|stack| stack.get().cloned()) else {
                return;
            };
            SLIDES.set(SLIDES.get() || stack.is_moving());
            if left > 0 {
                return turn::pause(LOOKS.1, left - 1, look);
            }
            let words = if SLIDES.get() {
                ns_string!("The pages slide")
            } else {
                ns_string!("The pages keep still")
            };
            if let Some(page) = stack.screens().last() {
                page.setTitle(Some(words));
            }
        }
        let deck = Deck::new(mtm);
        let window = UIWindow::new(mtm);
        window.setRootViewController(Some(&deck));
        window.makeKeyAndVisible();
        let stack = Stack::new(1, &[UIViewController::new(mtm)], settled, mtm);
        deck.add(&stack);
        deck.show(1);
        for _ in 0..6 {
            let page = UIViewController::new(mtm);
            stack.put(std::slice::from_ref(&page), true);
            assert!(stack.screens() == [page], "it names another page");
        }
        STACK.with(|own| {
            let _ = own.set(stack);
        });
        look(LOOKS.0);
        window
    }

    /// The screen of a call, in place of everything else.
    #[cfg(feature = "trial")]
    fn trial(what: &str, mtm: MainThreadMarker) -> Retained<UIWindow> {
        use objc2_ui_kit::UINavigationController;

        if what == "pages" {
            return pages(mtm);
        }
        if what == "hidden" {
            aulora_mobile_ios::trial::then_hides();
        }
        let screen = aulora_mobile_ios::trial::in_a_call(what == "covered", mtm);
        let new = mtm.alloc::<UINavigationController>();
        let stack = UINavigationController::initWithRootViewController(new, &screen);
        let window = UIWindow::new(mtm);
        window.setRootViewController(Some(&stack));
        window.makeKeyAndVisible();
        window
    }

    /// What the probe shows: the faults, or a call if the check asks for one.
    fn shown(mtm: MainThreadMarker) -> Retained<UIWindow> {
        #[cfg(feature = "trial")]
        if let Ok(what) = std::env::var("AULORA_TRIAL") {
            return trial(&what, mtm);
        }
        let label = UILabel::new(mtm);
        label.setText(Some(fields(mtm)));
        // Nearly as light as what is behind it.
        let faint = UILabel::new(mtm);
        faint.setText(Some(ns_string!("Hardly to be seen")));
        let light = UIColor::colorWithWhite_alpha(0.9, 1.);
        // SAFETY: the property accepts any color.
        unsafe { faint.setTextColor(Some(&light)) };
        // Without a name.
        let button = UIButton::new(mtm);
        button.setBackgroundColor(Some(&UIColor::blueColor()));
        let root = UIView::new(mtm);
        root.setBackgroundColor(Some(&UIColor::whiteColor()));
        let parts: [(&UIView, f64, f64); 3] = [
            (&label, 200., 300.),
            (&faint, 300., 300.),
            (&button, 400., 20.),
        ];
        for (part, top, width) in parts {
            let size = NSSize::new(width, width.min(60.));
            part.setFrame(NSRect::new(NSPoint::new(40., top), size));
            root.addSubview(part);
        }
        let controller = UIViewController::new(mtm);
        controller.setView(Some(&root));
        let window = UIWindow::new(mtm);
        window.setRootViewController(Some(&controller));
        window.makeKeyAndVisible();
        window
    }

    define_class!(
        // SAFETY: UIResponder has no subclassing requirements, and no Drop here.
        #[unsafe(super(UIResponder))]
        #[thread_kind = MainThreadOnly]
        #[name = "ProbeDelegate"]
        #[ivars = OnceCell<Retained<UIWindow>>]
        struct Delegate;

        impl Delegate {
            // UIKit creates this object, so the ivars are set in `init`.
            #[unsafe(method_id(init))]
            fn init(this: Allocated<Self>) -> Retained<Self> {
                let this = this.set_ivars(OnceCell::new());
                // SAFETY: UIResponder's designated initializer.
                unsafe { msg_send![super(this), init] }
            }
        }

        unsafe impl NSObjectProtocol for Delegate {}

        unsafe impl UIApplicationDelegate for Delegate {
            #[unsafe(method(application:didFinishLaunchingWithOptions:))]
            fn launched(&self, _: &UIApplication, _: Option<&AnyObject>) -> bool {
                let _ = self.ivars().set(shown(self.mtm()));
                true
            }
        }
    );
}
