use std::fmt;

/// Why an operation was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A width or height is zero, or a rectangle leaves the image.
    InvalidSize,
    /// The number of channels is not 1, 2, 3 or 4.
    InvalidChannels(usize),
    /// The stride is shorter than a row.
    InvalidStride,
    /// The buffer length does not match the dimensions.
    BufferTooSmall {
        /// Samples the dimensions take.
        needed: usize,
        /// Samples received.
        got: usize,
    },
    /// The image does not fit in memory.
    TooLarge,
    /// The two images differ in size or channels.
    SizeMismatch,
    /// An option is out of its range.
    InvalidOption,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidSize => write!(f, "the size is zero or outside the image"),
            Error::InvalidChannels(n) => write!(f, "{n} channels; only 1 to 4 work"),
            Error::InvalidStride => write!(f, "the stride is shorter than a row"),
            Error::BufferTooSmall { needed, got } => {
                write!(f, "the buffer has {got} samples and the size takes {needed}")
            }
            Error::TooLarge => write!(f, "the image does not fit in memory"),
            Error::SizeMismatch => write!(f, "the images differ in size or channels"),
            Error::InvalidOption => write!(f, "an option is out of its range"),
        }
    }
}

impl std::error::Error for Error {}
