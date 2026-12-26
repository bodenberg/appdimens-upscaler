<div align="center">

# AppDimens Upscaler

**Makes images and videos larger, smaller and lighter with the least possible loss, and with exactly the same result on every platform.**

[![ci](https://github.com/bodenberg/appdimens-upscaler/actions/workflows/ci.yml/badge.svg)](https://github.com/bodenberg/appdimens-upscaler/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache%202.0-15803d.svg)](LICENSE)

Part of the [AppDimens family](https://github.com/bodenberg/appdimens).

🇧🇷 [Resumo em português](#-resumo-em-português)

</div>

- **Upscaling** with Lanczos, back-projection (each round checks the result against the source and corrects it) and halo control.
- **Downscaling** in linear light, so fine bright detail keeps its brightness.
- **Compression**: lossless PNG and WebP, or the smallest WebP or JPEG that reaches a similarity you choose.
- **Video**: 8 to 16 bits, 4:2:0, 4:2:2, 4:4:4 and gray; keeps sound, subtitles, chapters, colour tags and chroma position. Uses the FFmpeg installed on the computer.
- **The same bits everywhere**: x86-64, ARM, Linux, Windows and macOS give identical pixels, checked in CI. The number of threads does not matter either.
- Pure mathematics: no neural network, no model to download, nothing invented in the image.

## What is lossless and what is not

| Operation | Lossless? |
|---|---|
| `image` to PNG or WebP (default), `video --lossless` | **Yes.** Every sample of the result is kept, checked by the tests. A lossless video is also decoded again and compared before the command reports success. |
| Upscaling with `--filter nearest` by a whole number | **Yes**, it can be undone exactly. |
| Other upscaling | No detail of the source is thrown away, but the new pixels are an estimate. Detail that the source never had cannot be recovered. |
| Downscaling | **No.** Fewer pixels hold less detail. The goal is to lose only what no longer fits. |
| JPEG, WebP with `--quality` or `--min-ssim`, video with `--crf` | **No**, but you choose how much. `--min-ssim` measures it. |

## Install

There are no published packages yet. With [Rust](https://rustup.rs) 1.89 or newer:

```sh
cargo install --git https://github.com/bodenberg/appdimens-upscaler appdimens-upscaler-cli
```

The library alone: `cargo add --git https://github.com/bodenberg/appdimens-upscaler appdimens-upscaler`.

For video, also install [FFmpeg](https://ffmpeg.org/download.html).

## Command line

```sh
appdimens-upscaler image photo.jpg photo@2x.png --scale 2
appdimens-upscaler image icon.png icon-48.webp --width 48
appdimens-upscaler image photo.png photo.webp --min-ssim 0.98    # smallest file at this quality
appdimens-upscaler image banner.png card.png -W 600 -H 400 --fit cover

appdimens-upscaler video clip.mp4 clip-4k.mkv --height 2160
appdimens-upscaler video clip.mov clip.mp4 --codec h264 --crf 18
appdimens-upscaler video clip.mp4 master.mkv --lossless

appdimens-upscaler compare original.png result.webp              # PSNR and SSIM
ffmpeg -i in.mp4 -f yuv4mpegpipe - | appdimens-upscaler y4m -s 2 | ffplay -
```

An error never leaves half a file behind, and nothing is replaced without `--overwrite`. `--help` lists everything.

Good to know:

- Colour profiles are kept and photos are turned upright. Other metadata (EXIF, GPS) is not copied.
- 16-bit images stay 16-bit in PNG. WebP and JPEG have 8 bits. JPEG has no transparency, so it becomes white.
- Animated images are refused. Variable frame rate becomes constant, in sync with the sound.
- HDR10 and HLG levels are kept, but not the mastering metadata of HDR10. Dolby Vision profile 5 is refused.
- AV1 is the default video codec because it makes the smallest files. Use `--codec h264` for old players.

## Rust

```rust
use appdimens_upscaler::{resize, ImageRef, Options};

let icon = ImageRef::new(&rgba, 40, 30, 4)?;
let twice = resize(icon, 80, 60, &Options::default())?;
```

| Crate | What it does |
|---|---|
| `appdimens-upscaler` | Resizing, YUV frames, PSNR and SSIM. No dependencies; also builds for WebAssembly. |
| `appdimens-upscaler-codecs` | PNG, WebP and JPEG. |
| `appdimens-upscaler-ffi` | C interface. |
| `appdimens-upscaler-cli` | Command line. |

`video::FrameResizer` is made for many frames of the same size: it prepares the filters once and reuses its memory.

## C, C++ and other languages

```sh
cargo build --release -p appdimens-upscaler-ffi   # shared and static library in target/release
```

```c
#include "appdimens_upscaler.h"   /* crates/ffi/include */

adu_resize_u8(src, src_len, 40, 30, 0, 4, dst, dst_len, 80, 60, 0, NULL);
```

Python, C#, Swift, Kotlin, Dart, Go and others can call the same functions through their C support.

## Quality, measured

Six photos reduced with four different filters, enlarged back and compared with the originals (mean PSNR in dB / SSIM, higher is better):

| Method | 2x | 3x | 4x |
|---|---|---|---|
| Bilinear (Pillow) | 30.38 / 0.8772 | 28.08 / 0.8074 | 26.63 / 0.7440 |
| Bicubic (Pillow) | 31.39 / 0.8993 | 28.58 / 0.8239 | 27.13 / 0.7640 |
| Lanczos (Pillow) | 31.77 / 0.9058 | 28.80 / 0.8299 | 27.31 / 0.7696 |
| **AppDimens Upscaler** | **32.16 / 0.9145** | **29.02 / 0.8388** | **27.50 / 0.7788** |

The gain over Lanczos is real but modest, 0.2 to 0.4 dB, as expected from mathematics alone. Repeat it with [`tools/quality/measure.py`](tools/quality/measure.py).

## Speed, measured

On 4 virtual cores of a 2.1 GHz Xeon with AVX2, one 4:2:0 video frame from 1080p to 4K:

| Setting | Time | Frames per second |
|---|---|---|
| Default (2 rounds of refinement, halo control) | 16 ms | about 60 |
| `--refine 0 --antiring 0` (plain Lanczos) | 5.5 ms | about 180 |

FFmpeg's own `scale` and `zscale` are faster at plain Lanczos; use them if speed matters more than quality or identical results. In real encodes, the video encoder takes most of the time.

**Why Rust?** The hot loops were also written in C with AVX2 intrinsics and in assembly. In [`tools/language-bench`](tools/language-bench) Rust is slightly faster in one loop and slightly slower in the other, with identical bits. So the project gets the speed without giving up memory safety, which matters for a program that opens files from anywhere.

## How it works

1. Samples become 32-bit floats: linear light for reductions, stored values for enlargements (measured to be better for each). Colour is weighted by alpha, so transparent pixels never bleed.
2. When enlarging, back-projection finds the small image that, enlarged and reduced again, gives the source back. Because every step is linear, this happens at the small size and costs little.
3. Each axis is filtered on its own, in bands per thread that fit in the cache.
4. Halo control pulls values towards the range of the four nearest source pixels.

Only basic operations and square roots are used, never the `sin` or `pow` of the operating system or fused multiply-add, which differ between machines. That is why the results are identical.

## Licences

Apache 2.0. Every dependency is compatible with it, which CI checks; see [THIRD_PARTY.md](THIRD_PARTY.md). FFmpeg is not included or linked: the program starts the one you installed, and its licence (LGPL or GPL, depending on the build) stays there. H.264 and HEVC may need patent licences in some countries; AV1, VP9 and FFV1 are designed to be royalty-free.

## 🇧🇷 Resumo em português

O **AppDimens Upscaler** aumenta, reduz e comprime imagens e vídeos com a menor perda possível, só com matemática (sem rede neural), e gera **exatamente os mesmos pixels** em qualquer sistema ou processador.

- **Sem perda de verdade:** salvar em PNG ou WebP (padrão), vídeo com `--lossless` e ampliação por número inteiro com `--filter nearest`.
- **Com perda, mas controlada:** reduzir o tamanho sempre descarta detalhe, e ampliar estima pixels novos. Em JPEG ou WebP, `--min-ssim 0.98` gera o menor arquivo que atinge a semelhança pedida.
- **Ampliação:** de 0,2 a 0,4 dB melhor que o Lanczos comum nas fotos medidas.
- **Vídeo:** mantém som, legendas, capítulos e cores. Precisa do FFmpeg instalado.
- **Outras linguagens:** use a interface em C.

## Author

**Jean Bodenberg** — [@bodenberg](https://github.com/bodenberg) · Apache 2.0
