use crate::Error;

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
    impl Sealed for f32 {}
}

/// Sample types: `u8`, `u16` and `f32`.
///
/// `f32` samples are not clamped, so HDR values above 1 pass through.
pub trait Sample: sealed::Sealed + Copy + Default + Send + Sync + PartialEq + 'static {
    /// The value of white (and of an opaque alpha).
    const MAX: f32;
    #[doc(hidden)]
    fn load(src: &[Self], out: &mut [f32], max: f32);
    #[doc(hidden)]
    fn store(src: &[f32], out: &mut [Self], max: f32);
    #[doc(hidden)]
    fn to_unit(self) -> f32;
    #[doc(hidden)]
    fn to_linear(self) -> f32;
    #[doc(hidden)]
    fn from_linear(v: f32) -> Self;
}

/// A borrowed image: rows of interleaved samples, `stride` samples apart.
#[derive(Clone, Copy, Debug)]
pub struct ImageRef<'a, T> {
    pub(crate) data: &'a [T],
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) channels: usize,
    pub(crate) stride: usize,
}

impl<'a, T: Sample> ImageRef<'a, T> {
    /// An image with 1 (gray), 2 (gray + alpha), 3 (RGB) or 4 (RGBA) channels and no
    /// space between rows.
    pub fn new(data: &'a [T], width: usize, height: usize, channels: usize) -> Result<Self, Error> {
        let stride = width.checked_mul(channels).ok_or(Error::TooLarge)?;
        Self::with_stride(data, width, height, channels, stride)
    }

    /// Like [`ImageRef::new`], with `stride` samples from one row to the next.
    pub fn with_stride(
        data: &'a [T],
        width: usize,
        height: usize,
        channels: usize,
        stride: usize,
    ) -> Result<Self, Error> {
        let needed = check(width, height, channels, stride)?;
        if data.len() < needed {
            return Err(Error::BufferTooSmall { needed, got: data.len() });
        }
        Ok(ImageRef { data, width, height, channels, stride })
    }

    /// Width in pixels.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> usize {
        self.height
    }

    /// Samples per pixel.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// The samples of row `y`, without the space after them.
    pub fn row(&self, y: usize) -> &'a [T] {
        &self.data[y * self.stride..][..self.width * self.channels]
    }

    /// The part of the image inside a rectangle, without copying it.
    pub fn crop(&self, x: usize, y: usize, width: usize, height: usize) -> Result<Self, Error> {
        let inside = |start: usize, size: usize, limit: usize| {
            size > 0 && start.checked_add(size).is_some_and(|end| end <= limit)
        };
        if !inside(x, width, self.width) || !inside(y, height, self.height) {
            return Err(Error::InvalidSize);
        }
        let data = &self.data[y * self.stride + x * self.channels..];
        Ok(ImageRef { data, width, height, ..*self })
    }
}

/// An image that owns its samples, without space between rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Image<T> {
    data: Vec<T>,
    width: usize,
    height: usize,
    channels: usize,
}

impl<T: Sample> Image<T> {
    /// Wraps samples. `data` must hold exactly `width * height * channels` of them.
    pub fn from_vec(
        data: Vec<T>,
        width: usize,
        height: usize,
        channels: usize,
    ) -> Result<Self, Error> {
        let stride = width.checked_mul(channels).ok_or(Error::TooLarge)?;
        let needed = check(width, height, channels, stride)?;
        if data.len() != needed {
            return Err(Error::BufferTooSmall { needed, got: data.len() });
        }
        Ok(Image { data, width, height, channels })
    }

    pub(crate) fn zeroed(width: usize, height: usize, channels: usize) -> Result<Self, Error> {
        let stride = width.checked_mul(channels).ok_or(Error::TooLarge)?;
        let len = check(width, height, channels, stride)?;
        Ok(Image { data: vec![T::default(); len], width, height, channels })
    }

    /// Width in pixels.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Height in pixels.
    pub fn height(&self) -> usize {
        self.height
    }

    /// Samples per pixel.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// All samples, row by row.
    pub fn data(&self) -> &[T] {
        &self.data
    }

    /// All samples, for writing.
    pub fn data_mut(&mut self) -> &mut [T] {
        &mut self.data
    }

    /// Gives the samples back.
    pub fn into_vec(self) -> Vec<T> {
        self.data
    }

    /// Borrows the image.
    pub fn as_ref(&self) -> ImageRef<'_, T> {
        ImageRef {
            data: &self.data,
            width: self.width,
            height: self.height,
            channels: self.channels,
            stride: self.width * self.channels,
        }
    }
}

/// Validates a layout and returns how many samples it takes.
pub(crate) fn check(
    width: usize,
    height: usize,
    channels: usize,
    stride: usize,
) -> Result<usize, Error> {
    if width == 0 || height == 0 {
        return Err(Error::InvalidSize);
    }
    if !(1..=4).contains(&channels) {
        return Err(Error::InvalidChannels(channels));
    }
    let row = width.checked_mul(channels).ok_or(Error::TooLarge)?;
    if stride < row {
        return Err(Error::InvalidStride);
    }
    // The last row does not need the space after it. The working copy is f32 with up
    // to 4 channels, so its size in bytes must fit too.
    let needed = stride.checked_mul(height - 1).and_then(|n| n.checked_add(row));
    let working = width.checked_mul(height).and_then(|n| n.checked_mul(16));
    match (needed, working) {
        (Some(needed), Some(bytes)) if bytes <= isize::MAX as usize => Ok(needed),
        _ => Err(Error::TooLarge),
    }
}
