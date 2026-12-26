/* Calls every function of the C interface. Built and run by tests/run.sh. */
#include "appdimens_upscaler.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(c)                                                    \
    do {                                                            \
        if (!(c)) {                                                 \
            fprintf(stderr, "line %d failed: %s\n", __LINE__, #c);  \
            return 1;                                               \
        }                                                           \
    } while (0)

int main(void) {
    enum { W = 40, H = 30 };
    static uint8_t src[W * H * 4], big[W * H * 4 * 4], back[W * H * 4];
    static uint16_t src16[W * H], big16[W * H * 4];
    static float srcf[W * H], bigf[W * H * 4];
    adu_options o;

    for (size_t i = 0; i < sizeof src; i++) src[i] = (uint8_t)(i * 7919 >> 3);
    for (size_t i = 0; i < W * H; i++) src16[i] = 40000, srcf[i] = 0.25f;

    CHECK(strcmp(adu_version(), EXPECTED_VERSION) == 0);
    adu_options_init(&o);
    CHECK(o.refine <= 16 && o.antiring >= 0 && o.antiring <= 1);
    o.filter = ADU_FILTER_NEAREST;
    CHECK(adu_resize_u8(src, sizeof src, W, H, 0, 4, big, sizeof big, W * 2, H * 2, 0, &o) == ADU_OK);
    CHECK(adu_resize_u8(big, sizeof big, W * 2, H * 2, W * 8, 4, back, sizeof back, W, H, 0, &o) == ADU_OK);
    CHECK(memcmp(src, back, sizeof src) == 0);

    CHECK(adu_resize_u16(src16, W * H, W, H, 0, 1, big16, W * H * 4, W * 2, H * 2, 0, NULL) == ADU_OK);
    CHECK(adu_resize_f32(srcf, W * H, W, H, 0, 1, bigf, W * H * 4, W * 2, H * 2, 0, NULL) == ADU_OK);
    for (size_t i = 0; i < W * H * 4; i++) CHECK(big16[i] == 40000 && bigf[i] > 0.2499f && bigf[i] < 0.2501f);

    size_t len = adu_frame_len(W, H, ADU_CHROMA_420, 8), len2 = adu_frame_len(W * 2, H * 2, ADU_CHROMA_420, 8);
    CHECK(len == W * H * 3 / 2 && len2 == W * H * 6);
    CHECK(adu_frame_len(W, H, 9, 8) == 0 && adu_frame_len(0, H, 1, 8) == 0 && adu_frame_len(W, H, 1, 300) == 0);
    adu_frame_resizer *resizer = NULL;
    CHECK(adu_frame_resizer_new(W, H, ADU_CHROMA_420, 8, ADU_SITING_LEFT, W * 2, H * 2, NULL, &resizer) == ADU_OK);
    CHECK(resizer != NULL);
    for (int i = 0; i < 3; i++) CHECK(adu_frame_resizer_run(resizer, src, len, big, len2) == ADU_OK);
    CHECK(adu_frame_resizer_run(resizer, src, len - 1, big, len2) == ADU_ERROR_BUFFER);
    CHECK(adu_frame_resizer_run(NULL, src, len, big, len2) == ADU_ERROR_NULL);
    adu_frame_resizer_free(resizer);
    adu_frame_resizer_free(NULL);
    CHECK(adu_frame_resizer_new(0, H, 1, 8, 0, 9, 9, NULL, &resizer) == ADU_ERROR_SIZE && resizer == NULL);
    CHECK(adu_frame_resizer_new(W, H, 1, 8, 7, 9, 9, NULL, &resizer) == ADU_ERROR_OPTION);

    /* Misuse returns codes. */
    CHECK(adu_resize_u8(NULL, 0, W, H, 0, 4, big, sizeof big, 9, 9, 0, NULL) == ADU_ERROR_NULL);
    CHECK(adu_resize_u16((const uint16_t *)(const void *)(src + 1), 9, 3, 3, 0, 1, big16, 9, 3, 3, 0, NULL) == ADU_ERROR_NULL);
    CHECK(adu_resize_u8(src, sizeof src, 0, H, 0, 4, big, sizeof big, 9, 9, 0, NULL) == ADU_ERROR_SIZE);
    CHECK(adu_resize_u8(src, sizeof src, W, H, 0, 5, big, sizeof big, 9, 9, 0, NULL) == ADU_ERROR_CHANNELS);
    CHECK(adu_resize_u8(src, sizeof src, W, H, 3, 4, big, sizeof big, 9, 9, 0, NULL) == ADU_ERROR_STRIDE);
    CHECK(adu_resize_u8(src, sizeof src - 1, W, H, 0, 4, big, sizeof big, 9, 9, 0, NULL) == ADU_ERROR_BUFFER);
    CHECK(adu_resize_u8(src, sizeof src, W, H, 0, 4, big, 10, 9, 9, 0, NULL) == ADU_ERROR_BUFFER);
    CHECK(adu_resize_u8(src, SIZE_MAX, W, H, 0, 4, big, sizeof big, 9, 9, 0, NULL) == ADU_ERROR_TOO_LARGE);
    o.filter = 99;
    CHECK(adu_resize_u8(src, sizeof src, W, H, 0, 4, big, sizeof big, 9, 9, 0, &o) == ADU_ERROR_OPTION);
    adu_options_init(&o);
    o.refine = 17;
    CHECK(adu_resize_u8(src, sizeof src, W, H, 0, 4, big, sizeof big, 9, 9, 0, &o) == ADU_ERROR_OPTION);
    CHECK(strlen(adu_error_message(ADU_ERROR_OPTION)) > 0 && strlen(adu_error_message(-5)) > 0);
    puts("C interface: ok");
    return 0;
}
