# Third-party software

The command line and the codecs crate use these Rust packages. The core crate and the C
interface use none. A program that you distribute with them must include their licence texts.

Two of them carry C code: `libwebp-sys` contains libwebp (BSD-3-Clause, Copyright Google Inc.)
and `libdeflate-sys` contains libdeflate (MIT, Copyright Eric Biggers and others).
`jpeg-encoder` asks for this notice: this software is based in part on the work of the
Independent JPEG Group.

| Package | Licence |
|---|---|
| [adler2](https://github.com/oyvindln/adler2) | 0BSD OR MIT OR Apache-2.0 |
| [anstream](https://github.com/rust-cli/anstyle.git) | MIT OR Apache-2.0 |
| [anstyle](https://github.com/rust-cli/anstyle.git) | MIT OR Apache-2.0 |
| [anstyle-parse](https://github.com/rust-cli/anstyle.git) | MIT OR Apache-2.0 |
| [anstyle-query](https://github.com/rust-cli/anstyle.git) | MIT OR Apache-2.0 |
| [anstyle-wincon](https://github.com/rust-cli/anstyle.git) | MIT OR Apache-2.0 |
| [bitflags](https://github.com/bitflags/bitflags) | MIT OR Apache-2.0 |
| [bytemuck](https://github.com/Lokathor/bytemuck) | Zlib OR Apache-2.0 OR MIT |
| [byteorder-lite](https://github.com/image-rs/byteorder-lite) | Unlicense OR MIT |
| [cfg-if](https://github.com/rust-lang/cfg-if) | MIT OR Apache-2.0 |
| [clap](https://github.com/clap-rs/clap) | MIT OR Apache-2.0 |
| [clap_builder](https://github.com/clap-rs/clap) | MIT OR Apache-2.0 |
| [clap_derive](https://github.com/clap-rs/clap) | MIT OR Apache-2.0 |
| [clap_lex](https://github.com/clap-rs/clap) | MIT OR Apache-2.0 |
| [colorchoice](https://github.com/rust-cli/anstyle.git) | MIT OR Apache-2.0 |
| [crc32fast](https://github.com/srijs/rust-crc32fast) | MIT OR Apache-2.0 |
| [crossbeam-deque](https://github.com/crossbeam-rs/crossbeam) | MIT OR Apache-2.0 |
| [crossbeam-epoch](https://github.com/crossbeam-rs/crossbeam) | MIT OR Apache-2.0 |
| [crossbeam-utils](https://github.com/crossbeam-rs/crossbeam) | MIT OR Apache-2.0 |
| [either](https://github.com/rayon-rs/either) | MIT OR Apache-2.0 |
| [equivalent](https://github.com/indexmap-rs/equivalent) | Apache-2.0 OR MIT |
| [fdeflate](https://github.com/image-rs/fdeflate) | MIT OR Apache-2.0 |
| [flate2](https://github.com/rust-lang/flate2-rs) | MIT OR Apache-2.0 |
| [hashbrown](https://github.com/rust-lang/hashbrown) | MIT OR Apache-2.0 |
| [heck](https://github.com/withoutboats/heck) | MIT OR Apache-2.0 |
| [image](https://github.com/image-rs/image) | MIT OR Apache-2.0 |
| [image-webp](https://github.com/image-rs/image-webp) | MIT OR Apache-2.0 |
| [indexmap](https://github.com/indexmap-rs/indexmap) | Apache-2.0 OR MIT |
| [is_terminal_polyfill](https://github.com/polyfill-rs/is_terminal_polyfill) | MIT OR Apache-2.0 |
| [itoa](https://github.com/dtolnay/itoa) | MIT OR Apache-2.0 |
| [jpeg-encoder](https://github.com/vstroebel/jpeg-encoder) | (MIT OR Apache-2.0) AND IJG |
| [libdeflate-sys](https://github.com/libdeflater/libdeflater) | Apache-2.0 |
| [libdeflater](https://github.com/libdeflater/libdeflater) | Apache-2.0 |
| [libwebp-sys](https://github.com/NoXF/libwebp-sys) | MIT |
| [log](https://github.com/rust-lang/log) | MIT OR Apache-2.0 |
| [memchr](https://github.com/BurntSushi/memchr) | Unlicense OR MIT |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) | MIT OR Zlib OR Apache-2.0 |
| [moxcms](https://github.com/awxkee/moxcms.git) | BSD-3-Clause OR Apache-2.0 |
| [num-traits](https://github.com/rust-num/num-traits) | MIT OR Apache-2.0 |
| [once_cell_polyfill](https://github.com/polyfill-rs/once_cell_polyfill) | MIT OR Apache-2.0 |
| [oxipng](https://github.com/oxipng/oxipng) | MIT |
| [png](https://github.com/image-rs/image-png) | MIT OR Apache-2.0 |
| [proc-macro2](https://github.com/dtolnay/proc-macro2) | MIT OR Apache-2.0 |
| [pxfm](https://github.com/awxkee/pxfm) | BSD-3-Clause OR Apache-2.0 |
| [quick-error](http://github.com/tailhook/quick-error) | MIT/Apache-2.0 |
| [quote](https://github.com/dtolnay/quote) | MIT OR Apache-2.0 |
| [rayon](https://github.com/rayon-rs/rayon) | MIT OR Apache-2.0 |
| [rayon-core](https://github.com/rayon-rs/rayon) | MIT OR Apache-2.0 |
| [rgb](https://github.com/kornelski/rust-rgb) | MIT |
| [rustc-hash](https://github.com/rust-lang/rustc-hash) | Apache-2.0 OR MIT |
| [serde](https://github.com/serde-rs/serde) | MIT OR Apache-2.0 |
| [serde_core](https://github.com/serde-rs/serde) | MIT OR Apache-2.0 |
| [serde_derive](https://github.com/serde-rs/serde) | MIT OR Apache-2.0 |
| [serde_json](https://github.com/serde-rs/json) | MIT OR Apache-2.0 |
| [simd-adler32](https://github.com/mcountryman/simd-adler32) | MIT |
| [strsim](https://github.com/rapidfuzz/strsim-rs) | MIT |
| [syn](https://github.com/dtolnay/syn) | MIT OR Apache-2.0 |
| [unicode-ident](https://github.com/dtolnay/unicode-ident) | (MIT OR Apache-2.0) AND Unicode-3.0 |
| [utf8parse](https://github.com/alacritty/vte) | Apache-2.0 OR MIT |
| [webp](https://github.com/jaredforth/webp.git) | MIT OR Apache-2.0 |
| [windows-link](https://github.com/microsoft/windows-rs) | MIT OR Apache-2.0 |
| [windows-sys](https://github.com/microsoft/windows-rs) | MIT OR Apache-2.0 |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | Zlib |
| [zmij](https://github.com/dtolnay/zmij) | MIT |
| [zune-core](https://github.com/etemesi254/zune-image) | MIT OR Apache-2.0 OR Zlib |
| [zune-jpeg](https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg) | MIT OR Apache-2.0 OR Zlib |
