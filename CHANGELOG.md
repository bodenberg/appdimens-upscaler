# Changelog

## 0.1.0 (not published yet)

- Resizing of 8-bit, 16-bit and float images with 1 to 4 channels, with identical results on every platform.
- Back-projection and halo control for enlargements; linear light for reductions.
- Planar YUV frames of 8 to 16 bits and YUV4MPEG2 streams, with the chroma position kept.
- PNG, WebP and JPEG: lossless, fixed quality, or the smallest file that reaches an SSIM.
- `video --lossless` decodes its result and compares every frame before it reports success.
- Command line for images and videos, and a C interface.
