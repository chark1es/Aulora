//! The few functions of PDFium that are needed, by hand: they are part of its public
//! interface, which hasn't changed them in years. All of it runs on one thread, as PDFium
//! asks for.
//!
//! PDFium gets no fonts of the system. It would read them from disk while it draws, which
//! the sandbox forbids, and a file would look different on each computer. Fonts that a file
//! brings along are drawn, and PDFium has its own ones for Latin letters. For Chinese,
//! Japanese and Korean there can be one font, which is opened before the sandbox closes.
use crate::{
    MOST_LETTERS, MOST_PAGE, MOST_PAGES, MOST_SIDE,
    wire::{Area, Refusal, Size, Text},
};
use libloading::Library;
use std::{
    collections::HashMap,
    ffi::{CString, c_char, c_int, c_uint, c_ulong, c_ushort, c_void},
    fs::File,
    io::{Read, Seek},
    path::Path,
    ptr::{NonNull, null, null_mut},
};

mod fields;

/// `FPDF_LIBRARY_CONFIG` in its second version.
#[repr(C)]
struct Config {
    version: c_int,
    font_paths: *const *const c_char,
    isolate: *mut c_void,
    slot: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct RawSize {
    width: f32,
    height: f32,
}

#[repr(C)]
#[derive(Default)]
struct RawBox {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

/// `FPDF_SYSFONTINFO` in its first version.
#[repr(C)]
struct Fonts {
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
    /// Open, and how long it is.
    fallback: Option<(File, usize)>,
}

/// The answers to PDFium's questions for fonts. There is one, for text in Chinese, Japanese
/// and Korean whose font isn't in the file: PDFium has nothing for that, and the page would
/// have holes. For everything else it has its own.
mod fonts {
    use super::*;

    /// Japanese, Korean, and simplified and traditional Chinese.
    const EASTERN: [c_int; 4] = [128, 129, 134, 136];

    pub extern "C" fn release(_: *mut Fonts) {}
    pub extern "C" fn list(_: *mut Fonts, _: *mut c_void) {}
    pub extern "C" fn map(
        own: *mut Fonts,
        _: c_int,
        _: c_int,
        charset: c_int,
        _: c_int,
        _: *const c_char,
        _: *mut c_int,
    ) -> *mut c_void {
        // SAFETY: PDFium gives back the pointer that it got, to something that is never freed.
        let fallback = unsafe { &(*own).fallback };
        match fallback.is_some() && EASTERN.contains(&charset) {
            // There is only one, so any name for it will do.
            true => own.cast(),
            false => null_mut(),
        }
    }
    pub extern "C" fn get(_: *mut Fonts, _: *const c_char) -> *mut c_void {
        null_mut()
    }
    /// The whole file for table 0. Without a place for it only its length.
    pub extern "C" fn data(
        own: *mut Fonts,
        _: *mut c_void,
        table: c_uint,
        to: *mut u8,
        size: c_ulong,
    ) -> c_ulong {
        // SAFETY: as above. Nothing else holds it, since all of PDFium runs on one thread.
        let fallback = unsafe { &mut (*own).fallback };
        let Some((file, length)) = fallback else {
            return 0;
        };
        let Some(whole) = c_ulong::try_from(*length).ok().filter(|_| table == 0) else {
            return 0;
        };
        if to.is_null() || size < whole {
            return whole;
        }
        // SAFETY: PDFium has made room for `size` bytes there.
        let to = unsafe { std::slice::from_raw_parts_mut(to, *length) };
        match file.rewind().and_then(|()| file.read_exact(to)) {
            Ok(()) => whole,
            Err(_) => 0,
        }
    }
    pub extern "C" fn name(_: *mut Fonts, _: *mut c_void, _: *mut c_char, _: c_ulong) -> c_ulong {
        0
    }
    pub extern "C" fn charset(_: *mut Fonts, _: *mut c_void) -> c_int {
        0
    }
    pub extern "C" fn delete(_: *mut Fonts, _: *mut c_void) {}
}

/// `FPDF_SYSTEMTIME`.
#[repr(C)]
#[derive(Default)]
struct Time([c_ushort; 8]);

/// `FPDF_FORMFILLINFO` in its first version. PDFium draws fields only with one of these. It is
/// meant for filling them in, and what it could do for that does nothing here: no scripts,
/// no addresses, no other pages, no clock.
#[repr(C)]
struct Forms {
    version: c_int,
    release: Option<extern "C" fn(*mut Forms)>,
    invalidate: extern "C" fn(*mut Forms, Raw, f64, f64, f64, f64),
    selected: Option<extern "C" fn(*mut Forms, Raw, f64, f64, f64, f64)>,
    cursor: extern "C" fn(*mut Forms, c_int),
    timer: extern "C" fn(*mut Forms, c_int, *mut c_void) -> c_int,
    no_timer: extern "C" fn(*mut Forms, c_int),
    time: extern "C" fn(*mut Forms) -> Time,
    changed: Option<extern "C" fn(*mut Forms)>,
    page: extern "C" fn(*mut Forms, Raw, c_int) -> Raw,
    this_page: extern "C" fn(*mut Forms, Raw) -> Raw,
    turned: extern "C" fn(*mut Forms, Raw) -> c_int,
    /// Everything after that isn't required, and there are fewer than this.
    rest: [usize; 32],
}

mod forms {
    use super::*;
    pub extern "C" fn invalidate(_: *mut Forms, _: Raw, _: f64, _: f64, _: f64, _: f64) {}
    pub extern "C" fn cursor(_: *mut Forms, _: c_int) {}
    pub extern "C" fn timer(_: *mut Forms, _: c_int, _: *mut c_void) -> c_int {
        0
    }
    pub extern "C" fn no_timer(_: *mut Forms, _: c_int) {}
    pub extern "C" fn time(_: *mut Forms) -> Time {
        Time::default()
    }
    pub extern "C" fn page(_: *mut Forms, _: Raw, _: c_int) -> Raw {
        null_mut()
    }
    pub extern "C" fn this_page(_: *mut Forms, _: Raw) -> Raw {
        null_mut()
    }
    pub extern "C" fn turned(_: *mut Forms, _: Raw) -> c_int {
        0
    }
}

/// Documents, pages, bitmaps and text pages are pointers that only PDFium looks into.
type Raw = *mut c_void;

macro_rules! api {
    ($($name:ident: fn($($argument:ty),*) $(-> $result:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api {
            $($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Api {
            /// # Safety
            /// The library has to be PDFium with the interface below, and has to stay
            /// loaded for as long as this is used.
            unsafe fn load(library: &Library) -> Result<Self, libloading::Error> {
                Ok(Self {
                    // SAFETY: as the caller promises.
                    $($name: unsafe {
                        *library.get(concat!(stringify!($name), "\0").as_bytes())?
                    },)*
                })
            }
        }
    };
}

api! {
    FPDF_InitLibraryWithConfig: fn(*const Config);
    FPDF_SetSystemFontInfo: fn(*mut Fonts);
    FPDF_LoadMemDocument64: fn(*const c_void, usize, *const c_char) -> Raw;
    FPDF_CloseDocument: fn(Raw);
    FPDF_GetLastError: fn() -> c_ulong;
    FPDF_GetPageCount: fn(Raw) -> c_int;
    FPDF_GetPageSizeByIndexF: fn(Raw, c_int, *mut RawSize) -> c_int;
    FPDF_LoadPage: fn(Raw, c_int) -> Raw;
    FPDF_ClosePage: fn(Raw);
    FPDFBitmap_CreateEx: fn(c_int, c_int, c_int, *mut c_void, c_int) -> Raw;
    FPDFBitmap_Destroy: fn(Raw);
    FPDF_RenderPageBitmap: fn(Raw, Raw, c_int, c_int, c_int, c_int, c_int, c_int);
    FPDF_PageToDevice: fn(Raw, c_int, c_int, c_int, c_int, c_int, f64, f64, *mut c_int, *mut c_int) -> c_int;
    FPDF_GetFormType: fn(Raw) -> c_int;
    FPDFDOC_InitFormFillEnvironment: fn(Raw, *mut Forms) -> Raw;
    FPDFDOC_ExitFormFillEnvironment: fn(Raw);
    FORM_OnAfterLoadPage: fn(Raw, Raw);
    FORM_OnBeforeClosePage: fn(Raw, Raw);
    FPDF_FFLDraw: fn(Raw, Raw, Raw, c_int, c_int, c_int, c_int, c_int, c_int);
    FPDFText_LoadPage: fn(Raw) -> Raw;
    FPDFText_ClosePage: fn(Raw);
    FPDFText_CountChars: fn(Raw) -> c_int;
    FPDFText_GetUnicode: fn(Raw, c_int) -> c_uint;
    FPDFText_GetLooseCharBox: fn(Raw, c_int, *mut RawBox) -> c_int;
    FPDFText_GetTextObject: fn(Raw, c_int) -> Raw;
    FPDFTextObj_GetTextRenderMode: fn(Raw) -> c_int;
    FPDFTextObj_GetFont: fn(Raw) -> Raw;
    FPDFFont_GetIsEmbedded: fn(Raw) -> c_int;
    FPDFFont_GetGlyphPath: fn(Raw, c_uint, f32) -> Raw;
    FPDFGlyphPath_CountGlyphSegments: fn(Raw) -> c_int;
    FPDFPage_GetAnnotCount: fn(Raw) -> c_int;
    FPDFPage_GetAnnot: fn(Raw, c_int) -> Raw;
    FPDFPage_CloseAnnot: fn(Raw);
    FPDFAnnot_GetSubtype: fn(Raw) -> c_int;
    FPDFAnnot_GetFlags: fn(Raw) -> c_int;
    FPDFAnnot_GetRect: fn(Raw, *mut RawBox) -> c_int;
    FPDFAnnot_GetStringValue: fn(Raw, *const c_char, *mut c_ushort, c_ulong) -> c_ulong;
    FPDFAnnot_GetFormFieldType: fn(Raw, Raw) -> c_int;
    FPDFAnnot_GetFormFieldFlags: fn(Raw, Raw) -> c_int;
    FPDFAnnot_GetFormFieldValue: fn(Raw, Raw, *mut c_ushort, c_ulong) -> c_ulong;
    FPDFAnnot_GetOptionCount: fn(Raw, Raw) -> c_int;
    FPDFAnnot_IsOptionSelected: fn(Raw, Raw, c_int) -> c_int;
    FPDFAnnot_GetOptionLabel: fn(Raw, Raw, c_int, *mut c_ushort, c_ulong) -> c_ulong;
    FPDFAnnot_IsChecked: fn(Raw, Raw) -> c_int;
}

const ERROR_PASSWORD: c_ulong = 4;
const ERROR_SECURITY: c_ulong = 5;
/// `FPDF_TEXTRENDERMODE_INVISIBLE` and `FPDF_TEXTRENDERMODE_CLIP`.
const INVISIBLE: c_int = 3;
const ONLY_CLIPS: c_int = 7;
/// `FORMTYPE_NONE`.
const NO_FORM: c_int = 0;
/// `FPDFBitmap_BGRA`.
const BGRA: c_int = 4;
/// `FPDF_ANNOT`: with the notes and marks that are on the page.
const ANNOTATIONS: c_int = 1;
/// `FPDF_NO_NATIVETEXT`: letters look the same on every system.
const OWN_LETTERS: c_int = 4;
/// The largest page that is offered, in points. The format itself ends at 14,400.
const MOST_POINTS: f32 = 20_000.0;
/// PDFium gives places on a page as whole numbers, so they are asked for this much larger.
const FINE: f32 = 64.0;

pub(crate) struct Pdfium {
    api: Api,
    /// One for all documents, and never freed.
    forms: *mut Forms,
    /// Never unloaded: PDFium doesn't promise that it can be.
    _library: std::mem::ManuallyDrop<Library>,
}

impl Pdfium {
    /// `fallback` is a font for text in Chinese, Japanese and Korean whose own one is missing.
    pub fn load(path: &Path, fallback: Option<&Path>) -> Result<Self, String> {
        let fallback = fallback.map(open_font).transpose();
        let fallback = fallback.map_err(|e| format!("the fallback font can't be opened: {e}"))?;
        let odd = |e: libloading::Error| format!("PDFium can't be loaded: {e}");
        // SAFETY: the app names the library that it brought along, whose checksum was
        // checked when the app was built. Loading it runs its code, as is the purpose.
        let library = unsafe { Library::new(path) }.map_err(odd)?;
        // SAFETY: the names and types are those of its header, and it is never unloaded.
        let api = unsafe { Api::load(&library) }.map_err(odd)?;
        let config = Config {
            version: 2,
            font_paths: null(),
            isolate: null_mut(),
            slot: 0,
        };
        // PDFium keeps the pointer.
        let fonts: *mut Fonts = Box::leak(Box::new(Fonts {
            version: 1,
            release: fonts::release,
            list: fonts::list,
            map: fonts::map,
            get: fonts::get,
            data: fonts::data,
            name: fonts::name,
            charset: fonts::charset,
            delete: fonts::delete,
            fallback,
        }));
        let forms = Box::leak(Box::new(Forms {
            version: 1,
            release: None,
            invalidate: forms::invalidate,
            selected: None,
            cursor: forms::cursor,
            timer: forms::timer,
            no_timer: forms::no_timer,
            time: forms::time,
            changed: None,
            page: forms::page,
            this_page: forms::this_page,
            turned: forms::turned,
            rest: [0; 32],
        }));
        // SAFETY: both have the layout of PDFium's header. The first is only read during
        // the call, and the second lives as long as the process.
        unsafe {
            (api.FPDF_InitLibraryWithConfig)(&config);
            (api.FPDF_SetSystemFontInfo)(fonts);
        }
        Ok(Self {
            api,
            forms,
            _library: std::mem::ManuallyDrop::new(library),
        })
    }
}

/// Its length is asked for now, since the sandbox allows no such question later.
fn open_font(path: &Path) -> std::io::Result<(File, usize)> {
    let file = File::open(path)?;
    let length = usize::try_from(file.metadata()?.len()).map_err(std::io::Error::other)?;
    Ok((file, length))
}

/// An open file, and the page that was used last.
pub(crate) struct Document<'a> {
    api: &'a Api,
    raw: NonNull<c_void>,
    /// What draws its fields, if it has any.
    form: Option<NonNull<c_void>>,
    count: u32,
    page: Option<(u32, NonNull<c_void>)>,
    /// PDFium reads from here until the document is closed.
    _bytes: Vec<u8>,
}

impl Drop for Document<'_> {
    fn drop(&mut self) {
        self.close_page();
        // SAFETY: both were opened by `open`, and its page is closed.
        unsafe {
            if let Some(form) = self.form {
                (self.api.FPDFDOC_ExitFormFillEnvironment)(form.as_ptr());
            }
            (self.api.FPDF_CloseDocument)(self.raw.as_ptr());
        }
    }
}

impl<'a> Document<'a> {
    pub fn open(
        pdfium: &'a Pdfium,
        bytes: Vec<u8>,
        password: Option<&str>,
    ) -> Result<Self, Refusal> {
        if bytes.is_empty() {
            return Err(Refusal::Damaged);
        }
        let api = &pdfium.api;
        let password = CString::new(password.unwrap_or_default());
        let password = password.map_err(|_| Refusal::Password)?;
        // SAFETY: the bytes aren't moved or changed until the document is closed, since the
        // vector is kept beside it. The password is only read during the call.
        let raw = unsafe {
            (api.FPDF_LoadMemDocument64)(bytes.as_ptr().cast(), bytes.len(), password.as_ptr())
        };
        let Some(raw) = NonNull::new(raw) else {
            // SAFETY: it takes nothing.
            return Err(match unsafe { (api.FPDF_GetLastError)() } {
                ERROR_PASSWORD => Refusal::Password,
                ERROR_SECURITY => Refusal::Encryption,
                _ => Refusal::Damaged,
            });
        };
        // SAFETY: the document is open, and what describes the form is never freed.
        let (count, form) = unsafe {
            let count = (api.FPDF_GetPageCount)(raw.as_ptr());
            let form = match (api.FPDF_GetFormType)(raw.as_ptr()) {
                NO_FORM => null_mut(),
                _ => (api.FPDFDOC_InitFormFillEnvironment)(raw.as_ptr(), pdfium.forms),
            };
            (count, NonNull::new(form))
        };
        Ok(Self {
            api,
            raw,
            form,
            count: u32::try_from(count).unwrap_or(0).min(MOST_PAGES),
            page: None,
            _bytes: bytes,
        })
    }

    pub fn sizes(&self) -> Vec<Size> {
        (0..self.count).map(|page| self.size(page)).collect()
    }

    /// Both are 0 for a page that can't be read or shown.
    fn size(&self, page: u32) -> Size {
        let mut size = RawSize::default();
        // SAFETY: the document is open, and `size` is a place for the answer. PDFium
        // refuses a number that is no page.
        let known = unsafe {
            (self.api.FPDF_GetPageSizeByIndexF)(self.raw.as_ptr(), number(page), &mut size)
        };
        let fits = |side: f32| side > 0.0 && side <= MOST_POINTS;
        if known == 0 || !fits(size.width) || !fits(size.height) {
            return Size::default();
        }
        Size {
            width: size.width,
            height: size.height,
        }
    }

    fn close_page(&mut self) {
        if let Some((_, raw)) = self.page.take() {
            // SAFETY: it was opened by `page`, and is taken away here.
            unsafe {
                if let Some(form) = self.form {
                    (self.api.FORM_OnBeforeClosePage)(raw.as_ptr(), form.as_ptr());
                }
                (self.api.FPDF_ClosePage)(raw.as_ptr());
            }
        }
    }

    /// The page and its size. It stays open for the next tile.
    fn page(&mut self, page: u32) -> Result<(NonNull<c_void>, Size), Refusal> {
        if page >= self.count {
            return Err(Refusal::NoSuchPage);
        }
        let size = self.size(page);
        if size == Size::default() {
            return Err(Refusal::Damaged);
        }
        if let Some((open, raw)) = self.page
            && open == page
        {
            return Ok((raw, size));
        }
        self.close_page();
        // SAFETY: the document is open.
        let raw = unsafe { (self.api.FPDF_LoadPage)(self.raw.as_ptr(), number(page)) };
        let raw = NonNull::new(raw).ok_or(Refusal::Damaged)?;
        if let Some(form) = self.form {
            // SAFETY: both are open.
            unsafe { (self.api.FORM_OnAfterLoadPage)(raw.as_ptr(), form.as_ptr()) }
        }
        self.page = Some((page, raw));
        Ok((raw, size))
    }

    /// Four bytes for each pixel, on white.
    pub fn tile(&mut self, page: u32, scale: f32, area: Area) -> Result<Vec<u8>, Refusal> {
        let fits = |side: u32| (1..=MOST_SIDE).contains(&side);
        if !fits(area.width) || !fits(area.height) {
            return Err(Refusal::TooLarge);
        }
        let (raw, size) = self.page(page)?;
        let (width, height) = (size.width * scale, size.height * scale);
        // Also false for a scale that is no number.
        let fits = |side: f32| side > 0.0 && side <= MOST_PAGE;
        if !fits(width) || !fits(height) {
            return Err(Refusal::TooLarge);
        }
        let side = |side: f32| (side.round() as c_int).max(1);
        let far = MOST_PAGE as c_int;
        let (x, y) = (area.x.clamp(-far, far), area.y.clamp(-far, far));
        let stride = area.width as usize * 4;
        let mut pixels = vec![0xff; stride * area.height as usize];
        // SAFETY: `pixels` has `stride` bytes for each line, and outlives the bitmap, which
        // is destroyed below. The page is open.
        unsafe {
            let bitmap = (self.api.FPDFBitmap_CreateEx)(
                number(area.width),
                number(area.height),
                BGRA,
                pixels.as_mut_ptr().cast(),
                stride as c_int,
            );
            if bitmap.is_null() {
                return Err(Refusal::TooLarge);
            }
            (self.api.FPDF_RenderPageBitmap)(
                bitmap,
                raw.as_ptr(),
                -x,
                -y,
                side(width),
                side(height),
                0,
                ANNOTATIONS | OWN_LETTERS,
            );
            // The call above leaves the fields out.
            if let Some(form) = self.form {
                (self.api.FPDF_FFLDraw)(
                    form.as_ptr(),
                    bitmap,
                    raw.as_ptr(),
                    -x,
                    -y,
                    side(width),
                    side(height),
                    0,
                    ANNOTATIONS | OWN_LETTERS,
                );
            }
            (self.api.FPDFBitmap_Destroy)(bitmap);
        }
        Ok(pixels)
    }

    /// With what is written in fields and text boxes.
    pub fn text(&mut self, page: u32) -> Result<Text, Refusal> {
        let (raw, size) = self.page(page)?;
        // SAFETY: the page is open, and stays so until this returns.
        let text = unsafe { (self.api.FPDFText_LoadPage)(raw.as_ptr()) };
        let text = NonNull::new(text).ok_or(Refusal::Damaged)?;
        // SAFETY: the text page is open.
        let count = unsafe { (self.api.FPDFText_CountChars)(text.as_ptr()) };
        let count = usize::try_from(count).unwrap_or(0);
        let mut found = Text {
            complete: count <= MOST_LETTERS,
            ..Text::default()
        };
        let mut half: Option<(u16, [f32; 4])> = None;
        let mut shapes = HashMap::new();
        for index in 0..count.min(MOST_LETTERS) as c_int {
            // SAFETY: the text page is open and has a letter with this number.
            let code = unsafe { (self.api.FPDFText_GetUnicode)(text.as_ptr(), index) };
            let place = self.place(raw, text, index, size);
            // Letters outside of the first 65,536 come in two halves.
            if let Some((first, before)) = half.take() {
                let second = u16::try_from(code).unwrap_or(0);
                if let Some(Ok(letter)) = char::decode_utf16([first, second]).next() {
                    found.text.push(letter);
                    found.boxes.push(around(before, place));
                    continue;
                }
                found.text.push(char::REPLACEMENT_CHARACTER);
                found.boxes.push(before);
            }
            match (char::from_u32(code), u16::try_from(code)) {
                (Some(letter), _) if letter != '\0' => {
                    found.missing = found.missing || self.hole(text, index, letter, &mut shapes);
                    found.text.push(letter);
                    found.boxes.push(place);
                }
                (None, Ok(first)) if (0xd800..0xdc00).contains(&first) => {
                    half = Some((first, place));
                }
                // PDFium doesn't know which letter it is.
                _ => {
                    found.text.push(char::REPLACEMENT_CHARACTER);
                    found.boxes.push(place);
                }
            }
        }
        if let Some((_, place)) = half {
            found.text.push(char::REPLACEMENT_CHARACTER);
            found.boxes.push(place);
        }
        // SAFETY: it was opened above and is closed once.
        unsafe { (self.api.FPDFText_ClosePage)(text.as_ptr()) }
        let (filled, all) = self.filled(raw, size);
        found.complete = found.complete && all;
        Ok(fields::insert(found, filled))
    }

    /// Whether a letter leaves a hole in the page, because its font isn't in the file and no
    /// other one has it. `known` has the letters of each font that were asked for before.
    fn hole(
        &self,
        text: NonNull<c_void>,
        index: c_int,
        letter: char,
        known: &mut HashMap<(Raw, char), bool>,
    ) -> bool {
        if letter.is_whitespace() || letter.is_control() {
            return false;
        }
        // SAFETY: the text page is open, and what it gives out belongs to its page.
        let font = unsafe {
            let object = (self.api.FPDFText_GetTextObject)(text.as_ptr(), index);
            // Behind a scan there is often text that nobody is meant to see.
            let hidden = |mode: c_int| matches!(mode, INVISIBLE | ONLY_CLIPS);
            if object.is_null() || hidden((self.api.FPDFTextObj_GetTextRenderMode)(object)) {
                return false;
            }
            (self.api.FPDFTextObj_GetFont)(object)
        };
        if font.is_null() {
            return false;
        }
        *known.entry((font, letter)).or_insert_with(|| {
            // SAFETY: the font belongs to the page too, and the size changes nothing about
            // whether there is a shape.
            unsafe {
                if (self.api.FPDFFont_GetIsEmbedded)(font) != 0 {
                    return false;
                }
                let shape = (self.api.FPDFFont_GetGlyphPath)(font, letter.into(), 10.0);
                shape.is_null() || (self.api.FPDFGlyphPath_CountGlyphSegments)(shape) <= 0
            }
        })
    }

    /// Where a letter is on the page as it is shown.
    fn place(
        &self,
        page: NonNull<c_void>,
        text: NonNull<c_void>,
        index: c_int,
        size: Size,
    ) -> [f32; 4] {
        let mut found = RawBox::default();
        // SAFETY: the text page is open, and `found` is a place for the answer.
        let known =
            unsafe { (self.api.FPDFText_GetLooseCharBox)(text.as_ptr(), index, &mut found) };
        match known {
            0 => [0.0; 4],
            _ => self.shown(page, &found, size),
        }
    }

    /// A place on the page as it is shown, turned and cut as the file says. All 0 for one
    /// without any width or height.
    fn shown(&self, page: NonNull<c_void>, found: &RawBox, size: Size) -> [f32; 4] {
        if found.left == found.right || found.top == found.bottom {
            return [0.0; 4];
        }
        let corner = |x: f32, y: f32| {
            let (mut across, mut down) = (0, 0);
            // SAFETY: the page is open, and both are places for the answer.
            let known = unsafe {
                (self.api.FPDF_PageToDevice)(
                    page.as_ptr(),
                    0,
                    0,
                    (size.width * FINE) as c_int,
                    (size.height * FINE) as c_int,
                    0,
                    x.into(),
                    y.into(),
                    &mut across,
                    &mut down,
                )
            };
            (known != 0).then_some((across as f32 / FINE, down as f32 / FINE))
        };
        match (
            corner(found.left, found.top),
            corner(found.right, found.bottom),
        ) {
            (Some((a, b)), Some((c, d))) => [a.min(c), b.min(d), a.max(c), b.max(d)],
            _ => [0.0; 4],
        }
    }
}

fn around(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if b == [0.0; 4] {
        return a;
    }
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Every number here is checked against a limit that fits.
fn number(value: u32) -> c_int {
    c_int::try_from(value).unwrap_or(c_int::MAX)
}
