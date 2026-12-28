//! The answers to PDFium's questions for fonts. It has its own ones for Latin letters, and
//! without these two pages have holes where a file doesn't bring its font along:
//!
//! - One for text in Chinese, Japanese and Korean.
//! - One for single letters that the font in use doesn't have, such as Greek, Cyrillic and
//!   Hebrew ones. PDFium looks for these in Arial, but only once it draws. While it loads a
//!   page it asks in the same words for Latin fonts, and gets none, so that those look as ever.
use std::{
    cell::Cell,
    ffi::{CStr, c_char, c_int, c_uint, c_ulong, c_void},
    fs::File,
    io::{Read, Seek},
    path::Path,
    ptr::{null_mut, without_provenance_mut},
};

/// Japanese, Korean, and simplified and traditional Chinese.
const EASTERN: [c_int; 4] = [128, 129, 134, 136];
/// What PDFium makes of `Arial`.
const ARIAL: &CStr = c"Helvetica";
/// What stands for the two fonts. PDFium only gives them back.
const FALLBACK: usize = 1;
const LETTERS: usize = 2;

/// `FPDF_SYSFONTINFO` in its first version.
#[repr(C)]
pub(super) struct Fonts {
    version: c_int,
    release: extern "C" fn(*mut Fonts),
    list: extern "C" fn(*mut Fonts, *mut c_void),
    map: extern "C" fn(
        *mut Fonts,
        c_int,
        c_int,
        c_int,
        c_int,
        *const c_char,
        *mut c_int,
    ) -> *mut c_void,
    get: extern "C" fn(*mut Fonts, *const c_char) -> *mut c_void,
    data: extern "C" fn(*mut Fonts, *mut c_void, c_uint, *mut u8, c_ulong) -> c_ulong,
    name: extern "C" fn(*mut Fonts, *mut c_void, *mut c_char, c_ulong) -> c_ulong,
    charset: extern "C" fn(*mut Fonts, *mut c_void) -> c_int,
    delete: extern "C" fn(*mut Fonts, *mut c_void),
    // From here on it is ours, and PDFium knows nothing of it.
    /// For Chinese, Japanese and Korean.
    fallback: Option<Font>,
    /// For letters that another font lacks.
    letters: Option<Font>,
    /// Whether PDFium is reading a page, and not drawing it.
    pub loading: Cell<bool>,
}

/// A font beside PDFium's own ones. Open, and how long it is.
struct Font {
    name: &'static CStr,
    file: File,
    length: usize,
}

impl Font {
    /// The length is asked for now, since the sandbox allows no such question later.
    fn open(name: &'static CStr, path: &Path) -> Result<Self, String> {
        let why =
            |e: &dyn std::fmt::Display| format!("the font {} can't be opened: {e}", path.display());
        let file = File::open(path).map_err(|e| why(&e))?;
        let length = file.metadata().map_err(|e| why(&e))?.len();
        let length = usize::try_from(length).map_err(|e| why(&e))?;
        Ok(Self { name, file, length })
    }
}

impl Fonts {
    /// `fallback` is for text in Chinese, Japanese and Korean, and `letters` for other letters
    /// that are missing.
    pub fn open(fallback: Option<&Path>, letters: Option<&Path>) -> Result<Self, String> {
        let open = |name, path: Option<&Path>| path.map(|path| Font::open(name, path)).transpose();
        Ok(Self {
            version: 1,
            release,
            list,
            map,
            get,
            data,
            name,
            charset,
            delete,
            fallback: open(c"Aulora fallback", fallback)?,
            letters: open(c"Aulora letters", letters)?,
            loading: Cell::new(false),
        })
    }
}

fn font(own: &Fonts, handle: *mut c_void) -> Option<&Font> {
    match handle.addr() {
        FALLBACK => own.fallback.as_ref(),
        LETTERS => own.letters.as_ref(),
        _ => None,
    }
}

extern "C" fn release(_: *mut Fonts) {}
extern "C" fn list(_: *mut Fonts, _: *mut c_void) {}
extern "C" fn map(
    own: *mut Fonts,
    _: c_int,
    _: c_int,
    charset: c_int,
    _: c_int,
    family: *const c_char,
    _: *mut c_int,
) -> *mut c_void {
    // SAFETY: PDFium gives back the pointer that it got, to something that is never freed
    // and never borrowed to be changed.
    let own = unsafe { &*own };
    if EASTERN.contains(&charset) {
        return match own.fallback {
            Some(_) => without_provenance_mut(FALLBACK),
            None => null_mut(),
        };
    }
    if own.letters.is_none() || own.loading.get() || family.is_null() {
        return null_mut();
    }
    // SAFETY: it is a name that ends with a zero, and stays for as long as this runs.
    match unsafe { CStr::from_ptr(family) } == ARIAL {
        true => without_provenance_mut(LETTERS),
        false => null_mut(),
    }
}
extern "C" fn get(_: *mut Fonts, _: *const c_char) -> *mut c_void {
    null_mut()
}
/// The whole file for table 0. Without a place for it only its length.
extern "C" fn data(
    own: *mut Fonts,
    handle: *mut c_void,
    table: c_uint,
    to: *mut u8,
    size: c_ulong,
) -> c_ulong {
    // SAFETY: as above.
    let Some(font) = font(unsafe { &*own }, handle) else {
        return 0;
    };
    let Some(whole) = c_ulong::try_from(font.length).ok().filter(|_| table == 0) else {
        return 0;
    };
    if to.is_null() || size < whole {
        return whole;
    }
    // SAFETY: PDFium has made room for `size` bytes there.
    let to = unsafe { std::slice::from_raw_parts_mut(to, font.length) };
    let mut file = &font.file;
    match file.rewind().and_then(|()| file.read_exact(to)) {
        Ok(()) => whole,
        Err(_) => 0,
    }
}
/// PDFium keeps the bytes under this name. Without it that would be the name in the
/// PDF, which can be the same one for both.
extern "C" fn name(
    own: *mut Fonts,
    handle: *mut c_void,
    to: *mut c_char,
    size: c_ulong,
) -> c_ulong {
    // SAFETY: as above.
    let Some(font) = font(unsafe { &*own }, handle) else {
        return 0;
    };
    let name = font.name.to_bytes();
    let length = name.len() as c_ulong;
    if !to.is_null() && size >= length {
        // SAFETY: PDFium has made room for `size` bytes there.
        unsafe {
            to.cast::<u8>()
                .copy_from_nonoverlapping(name.as_ptr(), name.len())
        }
    }
    length
}
extern "C" fn charset(_: *mut Fonts, _: *mut c_void) -> c_int {
    0
}
extern "C" fn delete(_: *mut Fonts, _: *mut c_void) {}
