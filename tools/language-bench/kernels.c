/* The two hot loops with hand-written AVX2 intrinsics. Same arithmetic as the Rust core. */
#include <immintrin.h>
#include <stddef.h>

void c_vertical(const float *ring, const size_t *rows, const float *weights, size_t taps,
                float *out, size_t len) {
    for (size_t x = 0; x + 32 <= len; x += 32) {
        __m256 a = _mm256_setzero_ps(), b = a, c = a, d = a;
        for (size_t k = 0; k < taps; k++) {
            const float *s = ring + rows[k] + x;
            __m256 w = _mm256_set1_ps(weights[k]);
            a = _mm256_add_ps(a, _mm256_mul_ps(_mm256_loadu_ps(s), w));
            b = _mm256_add_ps(b, _mm256_mul_ps(_mm256_loadu_ps(s + 8), w));
            c = _mm256_add_ps(c, _mm256_mul_ps(_mm256_loadu_ps(s + 16), w));
            d = _mm256_add_ps(d, _mm256_mul_ps(_mm256_loadu_ps(s + 24), w));
        }
        _mm256_storeu_ps(out + x, a);
        _mm256_storeu_ps(out + x + 8, b);
        _mm256_storeu_ps(out + x + 16, c);
        _mm256_storeu_ps(out + x + 24, d);
    }
}

void c_horizontal4(const float *src, const size_t *first, const float *weights, size_t taps,
                   float *out, size_t width) {
    for (size_t x = 0; x < width; x++, weights += taps, out += 4) {
        const float *s = src + first[x] * 4;
        __m256 a = _mm256_setzero_ps();
        for (size_t k = 0; k < taps; k += 2, s += 8) {
            __m256 w = _mm256_insertf128_ps(_mm256_castps128_ps256(_mm_set1_ps(weights[k])),
                                            _mm_set1_ps(weights[k + 1]), 1);
            a = _mm256_add_ps(a, _mm256_mul_ps(_mm256_loadu_ps(s), w));
        }
        _mm_storeu_ps(out, _mm_add_ps(_mm256_castps256_ps128(a), _mm256_extractf128_ps(a, 1)));
    }
}
