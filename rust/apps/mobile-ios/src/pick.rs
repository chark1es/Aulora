//! Choosing photos and documents, and taking a photo, in the sheets that iOS has for it. The
//! first two run outside of the app, which sees only what someone picks and needs no permission.
//! For the camera, iOS asks once.
//!
//! There are no bindings for PhotosUI and AVFoundation here, so the few calls are below.
use std::path::{Path, PathBuf};

use aulora_api::Id;
use aulora_screens::chat::Room;
use aulora_screens::drive::Goes;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSDictionary, NSInteger, NSItemProvider, NSString, NSURL, ns_string,
};
use objc2_ui_kit::{
    UIDocumentPickerDelegate, UIDocumentPickerViewController, UIImage, UIImagePickerController,
    UIImagePickerControllerOriginalImage, UIImagePickerControllerSourceType,
    UIModalPresentationStyle, UIViewController,
};
use objc2_uniform_type_identifiers::{UTType, UTTypeData, UTTypeText, UTTypeURL};

use crate::app;

#[link(name = "PhotosUI", kind = "framework")]
unsafe extern "C" {}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

/// What someone picks something for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Goal {
    Message(Room),
    /// A card of a board, by its account.
    Card(u64, Id),
    /// The same for Drive.
    Drive(u64, Goes),
    /// The picture of their profile, by its account.
    Portrait(u64),
}

impl Goal {
    pub fn account(&self) -> u64 {
        match self {
            Self::Message(room) => room.account,
            Self::Card(account, _) | Self::Drive(account, _) | Self::Portrait(account) => *account,
        }
    }
}

/// Where files come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Photos,
    Camera,
    Documents,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and no Drop here.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AuloraChooser"]
    #[ivars = Goal]
    pub struct Chooser;

    impl Chooser {
        /// The one method of PHPickerViewControllerDelegate. Nothing is picked if someone
        /// closed the sheet.
        #[unsafe(method(picker:didFinishPicking:))]
        fn photos(&self, sheet: &UIViewController, results: &NSArray) {
            sheet.dismissViewControllerAnimated_completion(true, None);
            let results = results.to_vec();
            let photos = results.iter().map(|result| {
                // SAFETY: a property that every PHPickerResult has, and that is never null.
                unsafe { msg_send![&**result, itemProvider] }
            });
            let photos: Vec<Retained<NSItemProvider>> = photos.collect();
            match self.ivars() {
                Goal::Portrait(account) => {
                    if let Some(photo) = photos.first() {
                        app::portrait(*account, photo);
                    }
                }
                goal => app::photos(goal, photos),
            }
        }

        /// Two methods of UIImagePickerControllerDelegate, whose sheet needs its delegate to be
        /// another kind too.
        #[unsafe(method(imagePickerController:didFinishPickingMediaWithInfo:))]
        fn shot(&self, sheet: &UIViewController, info: &NSDictionary<NSString, AnyObject>) {
            sheet.dismissViewControllerAnimated_completion(true, None);
            // SAFETY: a constant on every iOS.
            let found = info.objectForKey(unsafe { UIImagePickerControllerOriginalImage });
            let shot = found.and_then(|found| found.downcast::<UIImage>().ok());
            // For a profile there is only the photo library.
            let goal = self.ivars();
            if let Some(shot) = shot.filter(|_| !matches!(goal, Goal::Portrait(_))) {
                app::shot(goal, shot);
            }
        }

        #[unsafe(method(imagePickerControllerDidCancel:))]
        fn no_shot(&self, sheet: &UIViewController) {
            sheet.dismissViewControllerAnimated_completion(true, None);
        }
    }

    unsafe impl NSObjectProtocol for Chooser {}

    unsafe impl UIDocumentPickerDelegate for Chooser {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn documents(&self, _: &UIDocumentPickerViewController, urls: &NSArray<NSURL>) {
            let paths = urls.to_vec().into_iter();
            let paths: Vec<PathBuf> = paths.filter_map(|url| url.to_file_path()).collect();
            let goal = self.ivars();
            if !matches!(goal, Goal::Portrait(_)) {
                app::documents(goal, paths);
            }
        }
    }
);

/// The sheet, and what hears from it. The sheet holds that weakly, so it has to be kept.
pub struct Sheet {
    pub sheet: Retained<UIViewController>,
    _chooser: Retained<Chooser>,
}

impl Sheet {
    /// Lets someone pick up to `most` files. For a profile there is only the photo library, and
    /// Drive takes no films.
    pub fn new(from: Origin, goal: Goal, most: usize, mtm: MainThreadMarker) -> Option<Self> {
        let has_films = !matches!(goal, Goal::Portrait(_) | Goal::Drive(..));
        let chooser = Chooser::alloc(mtm).set_ivars(goal);
        // SAFETY: NSObject's initializer.
        let chooser: Retained<Chooser> = unsafe { msg_send![super(chooser), init] };
        let sheet = match from {
            Origin::Photos => photos(&chooser, most, has_films)?,
            Origin::Camera => camera(&chooser, mtm),
            Origin::Documents => documents(&chooser, most > 1, mtm),
        };
        Some(Self {
            sheet,
            _chooser: chooser,
        })
    }
}

fn photos(chooser: &Chooser, most: usize, has_films: bool) -> Option<Retained<UIViewController>> {
    // Zero would be any number of them.
    let most = most.max(1) as NSInteger;
    // PHPickerConfigurationAssetRepresentationModeCurrent. The app makes the JPEG itself.
    let as_it_is: NSInteger = 1;
    // SAFETY: initializers, a class method and properties of PhotosUI's classes, with what they
    // expect. This is the main thread, because the chooser lives there.
    let sheet: Retained<AnyObject> = unsafe {
        let setup: Retained<AnyObject> = msg_send![class!(PHPickerConfiguration), new];
        let pictures: Retained<AnyObject> = msg_send![class!(PHPickerFilter), imagesFilter];
        let mut kinds = vec![pictures];
        if has_films {
            kinds.push(msg_send![class!(PHPickerFilter), videosFilter]);
        }
        let kinds = NSArray::from_retained_slice(&kinds);
        let kinds: Retained<AnyObject> =
            msg_send![class!(PHPickerFilter), anyFilterMatchingSubfilters: &*kinds];
        let () = msg_send![&*setup, setFilter: &*kinds];
        let () = msg_send![&*setup, setSelectionLimit: most];
        let () = msg_send![&*setup, setPreferredAssetRepresentationMode: as_it_is];
        let new: Allocated<AnyObject> = msg_send![class!(PHPickerViewController), alloc];
        let sheet: Retained<AnyObject> = msg_send![new, initWithConfiguration: &*setup];
        let () = msg_send![&*sheet, setDelegate: chooser];
        sheet
    };
    sheet.downcast::<UIViewController>().ok()
}

/// A simulator has none.
pub fn has_camera(mtm: MainThreadMarker) -> bool {
    let camera = UIImagePickerControllerSourceType::Camera;
    UIImagePickerController::isSourceTypeAvailable(camera, mtm)
}

/// Whether someone has said that the app may not use the camera. iOS then shows a black
/// picture and doesn't say why.
pub fn is_camera_off() -> bool {
    // AVAuthorizationStatusRestricted and AVAuthorizationStatusDenied.
    const OFF: [NSInteger; 2] = [1, 2];
    // The value of AVMediaTypeVideo.
    let films = ns_string!("vide");
    // SAFETY: a class method of AVCaptureDevice, with the kind of argument that it expects.
    let status: NSInteger =
        unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: films] };
    OFF.contains(&status)
}

/// It only takes photos, as it does without being told.
fn camera(chooser: &Chooser, mtm: MainThreadMarker) -> Retained<UIViewController> {
    let sheet = UIImagePickerController::new(mtm);
    // UIKit throws if there is no camera, so nobody is offered one then.
    sheet.setSourceType(UIImagePickerControllerSourceType::Camera);
    sheet.setModalPresentationStyle(UIModalPresentationStyle::FullScreen);
    // SAFETY: it has the methods that the sheet calls, and is held weakly.
    unsafe { sheet.setDelegate(Some(chooser)) };
    Retained::into_super(Retained::into_super(sheet))
}

/// iOS copies what someone picks into the app's own temporary folder, and downloads it first
/// if it has to. Folders can't be picked.
fn documents(
    chooser: &Chooser,
    several: bool,
    mtm: MainThreadMarker,
) -> Retained<UIViewController> {
    // SAFETY: a constant on every iOS.
    let any = NSArray::from_slice(&[unsafe { UTTypeData }]);
    let new = mtm.alloc();
    let sheet = UIDocumentPickerViewController::initForOpeningContentTypes_asCopy(new, &any, true);
    sheet.setAllowsMultipleSelection(several);
    sheet.setDelegate(Some(ProtocolObject::from_ref(chooser)));
    Retained::into_super(sheet)
}

/// Whether the photo library has this as a picture, or as a film.
pub const PICTURE: &str = "public.image";
pub const FILM: &str = "public.movie";
/// A copied file has its address on the phone too.
pub const FILE_URL: &str = "public.file-url";

fn has(given: &NSItemProvider, kind: &str) -> bool {
    given.hasItemConformingToTypeIdentifier(&NSString::from_str(kind))
}

/// What to load of something that someone picked, pasted or dropped. Nothing if it is words or
/// the address of a page, which belong into the field. Text counts only if it is a file. The
/// address of a file is never what it stands for.
pub fn kind(given: &NSItemProvider) -> Option<Retained<NSString>> {
    for kind in [PICTURE, FILM] {
        if has(given, kind) {
            return Some(NSString::from_str(kind));
        }
    }
    let is_file = has(given, FILE_URL);
    let mut kinds = given.registeredTypeIdentifiers().to_vec().into_iter();
    kinds.find(|kind| {
        // SAFETY: constants on every iOS.
        let (data, url, text) = unsafe { (UTTypeData, UTTypeURL, UTTypeText) };
        UTType::typeWithIdentifier(kind).is_some_and(|kind| {
            kind.conformsToType(data)
                && !kind.conformsToType(url)
                && (is_file || !kind.conformsToType(text))
        })
    })
}

/// The name that the library has for a photo, without its ending, because that can change.
/// Another file needs its ending, and apps often leave that out.
pub fn name(photo: &NSItemProvider) -> String {
    if !has(photo, PICTURE) && !has(photo, FILM) {
        let name = photo.suggestedName().map(|name| name.to_string());
        let name = name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "File".into());
        if Path::new(&name).extension().is_some() {
            return name;
        }
        let ending = kind(photo).and_then(|kind| {
            let kind = UTType::typeWithIdentifier(&kind)?;
            kind.preferredFilenameExtension()
        });
        return match ending {
            Some(ending) => format!("{name}.{ending}"),
            None => name,
        };
    }
    let name = photo.suggestedName().map(|name| name.to_string());
    match stem(&name.unwrap_or_default()) {
        "" => "Photo".into(),
        stem => stem.into(),
    }
}

/// The name of a photo or a film without its ending. Any other one stays.
pub fn stem(name: &str) -> &str {
    let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
    let ending = ending.to_ascii_lowercase();
    let is_known = matches!(
        ending.as_str(),
        "heic"
            | "heif"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "dng"
            | "tiff"
            | "mov"
            | "mp4"
            | "m4v"
    );
    if is_known { stem } else { name }
}
