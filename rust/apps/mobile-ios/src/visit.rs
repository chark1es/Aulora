//! Signing in with a provider, in the sheet that iOS has for it. The app never sees what is
//! typed there, the person's Safari may already be signed in, and only this app gets the
//! address at the end, whichever others claim the same scheme.
//!
//! `objc2-authentication-services` leaves out what needs UIKit, so the few calls are here.
use aulora_api_client::is_page;
use block2::RcBlock;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadOnly, class, define_class, msg_send};
use objc2_foundation::{NSError, NSString, NSURL, ns_string};
use objc2_ui_kit::UIWindow;

#[link(name = "AuthenticationServices", kind = "framework")]
unsafe extern "C" {}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and no Drop here.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraVisitAnchor"]
    #[ivars = Retained<UIWindow>]
    struct Anchor;

    impl Anchor {
        /// The one method of ASWebAuthenticationPresentationContextProviding.
        #[unsafe(method_id(presentationAnchorForWebAuthenticationSession:))]
        fn window(&self, _: &AnyObject) -> Retained<UIWindow> {
            self.ivars().clone()
        }
    }

    unsafe impl NSObjectProtocol for Anchor {}
);

/// An open sheet. It has to be kept until it says that it is done.
pub struct Visit {
    session: Retained<AnyObject>,
    /// The session holds it weakly.
    _anchor: Retained<Anchor>,
}

impl Visit {
    /// Opens `page` over `window`. `done` hears the address that led back to the app, or
    /// nothing if someone closed the sheet. Nothing if there is no sheet.
    pub fn open(
        page: &str,
        window: &Retained<UIWindow>,
        done: impl Fn(Option<String>) + 'static,
    ) -> Option<Self> {
        // The sheet ends the app over any other scheme.
        if !is_page(page) {
            return None;
        }
        let page = NSURL::URLWithString(&NSString::from_str(page))?;
        let anchor = Anchor::alloc(window.mtm()).set_ivars(window.clone());
        // SAFETY: NSObject's initializer.
        let anchor: Retained<Anchor> = unsafe { msg_send![super(anchor), init] };
        let ended = RcBlock::new(move |address: *mut NSURL, _: *mut NSError| {
            // SAFETY: a valid URL or null, for the whole call.
            let address = unsafe { address.as_ref() };
            let address = address.and_then(NSURL::absoluteString);
            done(address.map(|address| address.to_string()));
        });
        // SAFETY: an initializer and methods of ASWebAuthenticationSession, with what they
        // expect. It copies the block, and calls it on the main thread.
        unsafe {
            let new: Allocated<AnyObject> = msg_send![class!(ASWebAuthenticationSession), alloc];
            let session: Option<Retained<AnyObject>> = msg_send![
                new,
                initWithURL: &*page,
                callbackURLScheme: ns_string!("aulora"),
                completionHandler: &*ended,
            ];
            let session = session?;
            let () = msg_send![&*session, setPresentationContextProvider: &*anchor];
            let starts: bool = msg_send![&*session, start];
            starts.then_some(Self {
                session,
                _anchor: anchor,
            })
        }
    }

    pub fn cancel(&self) {
        // SAFETY: takes nothing, and may be called at any time.
        let () = unsafe { msg_send![&*self.session, cancel] };
    }
}
