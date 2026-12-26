//! Image and video-frame upscaling and downscaling, the same bits on every platform.
//!
//! ```
//! use appdimens_upscaler::{resize, ImageRef, Options};
//!
//! let pixels = vec![128u8; 40 * 30 * 4];
//! let icon = ImageRef::new(&pixels, 40, 30, 4)?; // RGBA
//! let twice = resize(icon, 80, 60, &Options::default())?;
//! assert_eq!((twice.width(), twice.height()), (80, 60));
//! # Ok::<(), appdimens_upscaler::Error>(())
//! ```

mod color;
mod error;
mod filter;
mod fit;
mod image;
mod kernels;
mod math;
pub mod metrics;
mod resize;
pub mod video;

pub use error::Error;
pub use filter::Filter;
pub use fit::{fit, Fit, Placement};
pub use image::{Image, ImageRef, Sample};
pub use resize::{resize, resize_into, ColorMode, Options};
