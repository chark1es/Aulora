//! The few functions of PDFium that are needed, by hand: they are part of its public
//! interface, which hasn't changed them in years. All of it runs on one thread, as PDFium
//! asks for.
//!
//! PDFium gets no fonts of the system. It would read them from disk while it draws, which
//! the sandbox forbids, and a file would look different on each computer. Fonts that a file
//! brings along are drawn, and PDFium has its own ones for the fourteen standard names.
use crate::{
    MOST_LETTERS, MOST_PAGE, MOST_PAGES, MOST_SIDE,
    wire::{Area, Refusal, Size, Text},
};
use libloading::Library;
use std::{
    ffi::{CString, c_char, c_int, c_uint, c_ulong, c_void},
    path::Path,
    ptr::{NonNull, null, null_mut},
};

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
}

/// Answers that there is no font, whatever is asked.
mod none {
    use super::*;
    pub extern "C" fn release(_: *mut Fonts) {}
    pub extern "C" fn list(_: *mut Fonts, _: *mut c_void) {}
    pub extern "C" fn map(
        _: *mut Fonts,
        _: c_int,
        _: c_int,
        _: c_int,
        _: c_int,
        _: *const c_char,
        _: *mut c_int,
    ) -> *mut c_void {
        null_mut()
    }
    pub extern "C" fn get(_: *mut Fonts, _: *const c_char) -> *mut c_void {
        null_mut()
    }
    pub extern "C" fn data(
        _: *mut Fonts,
        _: *mut c_void,
        _: c_uint,
        _: *mut u8,
        _: c_ulong,
    ) -> c_ulong {
        0
    }
    pub extern "C" fn name(_: *mut Fonts, _: *mut c_void, _: *mut c_char, _: c_ulong) -> c_ulong {
        0
    }
    pub extern "C" fn charset(_: *mut Fonts, _: *mut c_void) -> c_int {
        0
    }
    pub extern "C" fn delete(_: *mut Fonts, _: *mut c_void) {}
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
    FPDFText_LoadPage: fn(Raw) -> Raw;
    FPDFText_ClosePage: fn(Raw);
    FPDFText_CountChars: fn(Raw) -> c_int;
    FPDFText_GetUnicode: fn(Raw, c_int) -> c_uint;
    FPDFText_GetLooseCharBox: fn(Raw, c_int, *mut RawBox) -> c_int;
}

const ERROR_PASSWORD: c_ulong = 4;
const ERROR_SECURITY: c_ulong = 5;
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
    /// Never unloaded: PDFium doesn't promise that it can be.
    _library: std::mem::ManuallyDrop<Library>,
}

impl Pdfium {
    pub fn load(path: &Path) -> Result<Self, String> {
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
        let fonts = Box::leak(Box::new(Fonts {
            version: 1,
            release: none::release,
            list: none::list,
            map: none::map,
            get: none::get,
            data: none::data,
            name: none::name,
            charset: none::charset,
            delete: none::delete,
        }));
        // SAFETY: both have the layout of PDFium's header. The first is only read during
        // the call, and the second lives as long as the process.
        unsafe {
            (api.FPDF_InitLibraryWithConfig)(&config);
            (api.FPDF_SetSystemFontInfo)(fonts);
        }
        Ok(Self {
            api,
            _library: std::mem::ManuallyDrop::new(library),
        })
    }
}

/// An open file, and the page that was used last.
pub(crate) struct Document<'a> {
    api: &'a Api,
    raw: NonNull<c_void>,
    count: u32,
    page: Option<(u32, NonNull<c_void>)>,
    /// PDFium reads from here until the document is closed.
    _bytes: Vec<u8>,
}

impl Drop for Document<'_> {
    fn drop(&mut self) {
        self.close_page();
        // SAFETY: it was opened by `open`, and its page is closed.
        unsafe { (self.api.FPDF_CloseDocument)(self.raw.as_ptr()) }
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
        // SAFETY: the document is open.
        let count = unsafe { (api.FPDF_GetPageCount)(raw.as_ptr()) };
        Ok(Self {
            api,
            raw,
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
            unsafe { (self.api.FPDF_ClosePage)(raw.as_ptr()) }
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
            (self.api.FPDFBitmap_Destroy)(bitmap);
        }
        Ok(pixels)
    }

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
        Ok(found)
    }

    /// Where a letter is on the page as it is shown, turned and cut as the file says.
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
        let empty = found.left == found.right || found.top == found.bottom;
        if known == 0 || empty {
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
