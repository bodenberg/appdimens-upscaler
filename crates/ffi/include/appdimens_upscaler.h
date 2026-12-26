/*
 * appdimens-upscaler: image and video-frame resizing with the same bits on every platform.
 * SPDX-License-Identifier: Apache-2.0
 *
 * Every function that can fail returns ADU_OK or one of the ADU_ERROR_ codes.
 * All functions may be called from several threads at the same time.
 */
#ifndef APPDIMENS_UPSCALER_H
#define APPDIMENS_UPSCALER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum {
    ADU_OK = 0,
    ADU_ERROR_NULL = 1,          /* a pointer is NULL or not aligned */
    ADU_ERROR_SIZE = 2,          /* a width or height is zero */
    ADU_ERROR_CHANNELS = 3,      /* channels is not 1 to 4 */
    ADU_ERROR_STRIDE = 4,        /* a stride is shorter than its row */
    ADU_ERROR_BUFFER = 5,        /* a buffer length does not match its size */
    ADU_ERROR_TOO_LARGE = 6,     /* the image does not fit in memory */
    ADU_ERROR_OPTION = 7,        /* an option is out of range */
    ADU_ERROR_INTERNAL = 8       /* a bug; please report it */
};

enum {
    ADU_FILTER_AUTO = 0, ADU_FILTER_NEAREST = 1, ADU_FILTER_BOX = 2, ADU_FILTER_BILINEAR = 3,
    ADU_FILTER_CATMULL_ROM = 4, ADU_FILTER_MITCHELL = 5, ADU_FILTER_LANCZOS2 = 6,
    ADU_FILTER_LANCZOS3 = 7
};

/* AUTO: linear light when reducing, stored values when enlarging. */
enum { ADU_COLOR_AUTO = 0, ADU_COLOR_LINEAR = 1, ADU_COLOR_STORED = 2 };

enum { ADU_CHROMA_MONO = 0, ADU_CHROMA_420 = 1, ADU_CHROMA_422 = 2, ADU_CHROMA_444 = 3 };

/* Where chroma samples sit. LEFT is usual in video files. */
enum { ADU_SITING_LEFT = 0, ADU_SITING_CENTER = 1, ADU_SITING_TOP_LEFT = 2 };

typedef struct adu_options {
    uint32_t filter;   /* ADU_FILTER_ */
    uint32_t color;    /* ADU_COLOR_ */
    uint32_t refine;   /* rounds of back-projection when enlarging, 0 to 16 */
    float antiring;    /* halo control when enlarging, 0 to 1 */
    uint32_t threads;  /* 0 for all; the result does not depend on it */
} adu_options;

/* Fills in the defaults. Call it before changing single fields. */
void adu_options_init(adu_options *options);

/*
 * Resizes interleaved pixels of 1 (gray), 2 (gray + alpha), 3 (RGB) or 4 (RGBA) channels.
 * Lengths and strides count samples, not bytes. A stride of 0 means no space between
 * rows. The buffers must not overlap. options may be NULL for the defaults.
 */
int32_t adu_resize_u8(const uint8_t *src, size_t src_len, uint32_t src_width,
                      uint32_t src_height, size_t src_stride, uint32_t channels, uint8_t *dst,
                      size_t dst_len, uint32_t dst_width, uint32_t dst_height,
                      size_t dst_stride, const adu_options *options);
int32_t adu_resize_u16(const uint16_t *src, size_t src_len, uint32_t src_width,
                       uint32_t src_height, size_t src_stride, uint32_t channels, uint16_t *dst,
                       size_t dst_len, uint32_t dst_width, uint32_t dst_height,
                       size_t dst_stride, const adu_options *options);
int32_t adu_resize_f32(const float *src, size_t src_len, uint32_t src_width,
                       uint32_t src_height, size_t src_stride, uint32_t channels, float *dst,
                       size_t dst_len, uint32_t dst_width, uint32_t dst_height,
                       size_t dst_stride, const adu_options *options);

/* Bytes of one planar YUV frame, or 0 if the layout is not valid. */
size_t adu_frame_len(uint32_t width, uint32_t height, uint32_t chroma, uint32_t depth);

/*
 * Resizes one planar YUV frame: planes one after the other, without space between rows.
 * depth is 8 to 16; more than 8 bits are little-endian 16-bit samples. Lengths are bytes
 * and must be exactly adu_frame_len.
 */
int32_t adu_resize_frame(const uint8_t *src, size_t src_len, uint32_t src_width,
                         uint32_t src_height, uint32_t chroma, uint32_t depth, uint32_t siting,
                         uint8_t *dst, size_t dst_len, uint32_t dst_width, uint32_t dst_height,
                         const adu_options *options);

/* English text for a code. Never NULL; do not free it. */
const char *adu_error_message(int32_t code);

/* Version of the library, such as "0.1.0". Do not free it. */
const char *adu_version(void);

#ifdef __cplusplus
}
#endif
#endif
