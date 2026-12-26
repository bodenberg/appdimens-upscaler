//! C interface. The documentation for callers is in `include/appdimens_upscaler.h`.

use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

use appdimens_upscaler::video::{Chroma, FrameFormat, FrameResizer, Siting};
use appdimens_upscaler::{resize_into, ColorMode, Error, Filter, ImageRef, Options, Sample};

const OK: i32 = 0;
const NULL: i32 = 1;
const OPTION: i32 = 7;
const INTERNAL: i32 = 8;

/// `adu_options` in the header.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AduOptions {
    filter: u32,
    color: u32,
    refine: u32,
    antiring: f32,
    threads: u32,
}

fn code(error: &Error) -> i32 {
    match error {
        Error::InvalidSize => 2,
        Error::InvalidChannels(_) => 3,
        Error::InvalidStride => 4,
        Error::BufferTooSmall { .. } => 5,
        Error::TooLarge => 6,
        Error::InvalidOption => OPTION,
        _ => INTERNAL,
    }
}

/// Runs `work` and turns errors and panics into codes.
fn guard(work: impl FnOnce() -> Result<(), i32>) -> i32 {
    match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(())) => OK,
        Ok(Err(code)) => code,
        Err(_) => INTERNAL,
    }
}

/// # Safety
/// `options` must be null or point to a valid `AduOptions`.
unsafe fn read_options(options: *const AduOptions) -> Result<Options, i32> {
    let mut out = Options::default();
    // SAFETY: promised by the caller.
    let Some(o) = (unsafe { options.as_ref() }) else { return Ok(out) };
    out.filter = match o.filter {
        0 => Filter::Auto,
        n => *Filter::ALL.get(n as usize - 1).ok_or(OPTION)?,
    };
    out.color = match o.color {
        0 => ColorMode::Auto,
        1 => ColorMode::Linear,
        2 => ColorMode::Stored,
        _ => return Err(OPTION),
    };
    out.refine = u8::try_from(o.refine).map_err(|_| OPTION)?;
    out.antiring = o.antiring;
    out.threads = o.threads as usize;
    Ok(out)
}

/// # Safety
/// If `data` is not null, it must be valid for reading `len` values during `'a`.
unsafe fn input<'a, T>(data: *const T, len: usize) -> Result<&'a [T], i32> {
    if data.is_null() || !data.is_aligned() {
        return Err(NULL);
    }
    if len > isize::MAX as usize / size_of::<T>() {
        return Err(code(&Error::TooLarge));
    }
    // SAFETY: not null, aligned, not too long, and valid by the caller's promise.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

/// # Safety
/// Like [`input`], for writing, and nothing else may use the memory meanwhile.
unsafe fn output<'a, T>(data: *mut T, len: usize) -> Result<&'a mut [T], i32> {
    if data.is_null() || !data.is_aligned() {
        return Err(NULL);
    }
    if len > isize::MAX as usize / size_of::<T>() {
        return Err(code(&Error::TooLarge));
    }
    // SAFETY: not null, aligned, not too long, and exclusive by the caller's promise.
    Ok(unsafe { std::slice::from_raw_parts_mut(data, len) })
}

/// # Safety
/// The pointers must follow the rules in the header.
#[allow(clippy::too_many_arguments)]
unsafe fn resize_pixels<T: Sample>(
    src: *const T,
    src_len: usize,
    (sw, sh, src_stride): (u32, u32, usize),
    channels: u32,
    dst: *mut T,
    dst_len: usize,
    (dw, dh, dst_stride): (u32, u32, usize),
    options: *const AduOptions,
) -> i32 {
    guard(|| {
        // SAFETY: promised by the caller.
        let (src, dst, options) =
            unsafe { (input(src, src_len)?, output(dst, dst_len)?, read_options(options)?) };
        let fail = |e: Error| code(&e);
        let channels = channels as usize;
        let stride = |given: usize, width: u32| match given {
            0 => (width as usize).checked_mul(channels).ok_or(code(&Error::TooLarge)),
            n => Ok(n),
        };
        let (from, to) = (stride(src_stride, sw)?, stride(dst_stride, dw)?);
        let image = ImageRef::with_stride(src, sw as usize, sh as usize, channels, from);
        resize_into(image.map_err(fail)?, dst, dw as usize, dh as usize, to, &options).map_err(fail)
    })
}

macro_rules! resize_function {
    ($name:ident, $type:ty) => {
        /// See the header.
        ///
        /// # Safety
        /// The pointers must follow the rules in the header.
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            src: *const $type,
            src_len: usize,
            src_width: u32,
            src_height: u32,
            src_stride: usize,
            channels: u32,
            dst: *mut $type,
            dst_len: usize,
            dst_width: u32,
            dst_height: u32,
            dst_stride: usize,
            options: *const AduOptions,
        ) -> i32 {
            // SAFETY: the same rules.
            unsafe {
                resize_pixels(
                    src,
                    src_len,
                    (src_width, src_height, src_stride),
                    channels,
                    dst,
                    dst_len,
                    (dst_width, dst_height, dst_stride),
                    options,
                )
            }
        }
    };
}

resize_function!(adu_resize_u8, u8);
resize_function!(adu_resize_u16, u16);
resize_function!(adu_resize_f32, f32);

/// See the header.
///
/// # Safety
/// `options` must be null or valid for writing an `AduOptions`.
#[no_mangle]
pub unsafe extern "C" fn adu_options_init(options: *mut AduOptions) {
    let default = Options::default();
    if !options.is_null() {
        // SAFETY: not null, and valid by the caller's promise.
        unsafe {
            options.write(AduOptions {
                filter: 0,
                color: 0,
                refine: u32::from(default.refine),
                antiring: default.antiring,
                threads: 0,
            });
        }
    }
}

fn frame_format(width: u32, height: u32, chroma: u32, depth: u32) -> Result<FrameFormat, i32> {
    let chroma = match chroma {
        0 => Chroma::Mono,
        1 => Chroma::C420,
        2 => Chroma::C422,
        3 => Chroma::C444,
        _ => return Err(OPTION),
    };
    let depth = u8::try_from(depth).map_err(|_| OPTION)?;
    Ok(FrameFormat { width: width as usize, height: height as usize, chroma, depth })
}

/// See the header.
#[no_mangle]
pub extern "C" fn adu_frame_len(width: u32, height: u32, chroma: u32, depth: u32) -> usize {
    frame_format(width, height, chroma, depth).map_or(0, |f| f.frame_len().unwrap_or(0))
}

/// See the header.
///
/// # Safety
/// The pointers must follow the rules in the header.
#[no_mangle]
pub unsafe extern "C" fn adu_frame_resizer_new(
    src_width: u32,
    src_height: u32,
    chroma: u32,
    depth: u32,
    siting: u32,
    dst_width: u32,
    dst_height: u32,
    options: *const AduOptions,
    out: *mut *mut FrameResizer,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return NULL;
    }
    // SAFETY: just checked, and valid by the caller's promise.
    unsafe { out.write(std::ptr::null_mut()) };
    guard(|| {
        // SAFETY: promised by the caller.
        let options = unsafe { read_options(options)? };
        let siting = match siting {
            0 => Siting::Left,
            1 => Siting::Center,
            2 => Siting::TopLeft,
            _ => return Err(OPTION),
        };
        let from = frame_format(src_width, src_height, chroma, depth)?;
        let size = (dst_width as usize, dst_height as usize);
        let resizer = FrameResizer::new(from, size, siting, &options).map_err(|e| code(&e))?;
        // SAFETY: checked above.
        unsafe { out.write(Box::into_raw(Box::new(resizer))) };
        Ok(())
    })
}

/// See the header.
///
/// # Safety
/// The pointers must follow the rules in the header.
#[no_mangle]
pub unsafe extern "C" fn adu_frame_resizer_run(
    resizer: *mut FrameResizer,
    src: *const u8,
    src_len: usize,
    dst: *mut u8,
    dst_len: usize,
) -> i32 {
    guard(|| {
        // SAFETY: promised by the caller.
        let (resizer, src, dst) =
            unsafe { (resizer.as_mut().ok_or(NULL)?, input(src, src_len)?, output(dst, dst_len)?) };
        resizer.resize(src, dst).map_err(|e| code(&e))
    })
}

/// See the header.
///
/// # Safety
/// `resizer` must be null or come from `adu_frame_resizer_new`, and not be used again.
#[no_mangle]
pub unsafe extern "C" fn adu_frame_resizer_free(resizer: *mut FrameResizer) {
    if !resizer.is_null() {
        // SAFETY: it came from `Box::into_raw`.
        drop(unsafe { Box::from_raw(resizer) });
    }
}

/// See the header.
#[no_mangle]
pub extern "C" fn adu_error_message(code: i32) -> *const c_char {
    let text: &CStr = match code {
        OK => c"no error",
        NULL => c"a pointer is NULL or not aligned",
        2 => c"a width or height is zero",
        3 => c"only 1 to 4 channels work",
        4 => c"a stride is shorter than its row",
        5 => c"a buffer length does not match its size",
        6 => c"the image does not fit in memory",
        OPTION => c"an option is out of range",
        _ => c"internal error",
    };
    text.as_ptr()
}

/// See the header.
#[no_mangle]
pub extern "C" fn adu_version() -> *const c_char {
    const VERSION: &CStr =
        match CStr::from_bytes_with_nul(concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes()) {
            Ok(v) => v,
            Err(_) => panic!("the version has no NUL inside"),
        };
    VERSION.as_ptr()
}
