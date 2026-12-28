// Measures how many milliseconds libass takes for a picture of a script, on
// average, without and with painting what it returns. See benches/speed.rs.
// cc -O3 tools/libass_speed.c -o target/libass_speed $(pkg-config --cflags --libs libass)
#include <ass/ass.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __SSE2__
#include <emmintrin.h>
#endif

enum { WIDTH = 1920, HEIGHT = 1080, PICTURES = 48, ROUNDS = 3 };

static void quiet(int level, const char *fmt, va_list va, void *data) {}

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}

#ifdef __SSE2__
static __m128i divide(__m128i v) {
    return _mm_mulhi_epu16(_mm_add_epi16(v, _mm_set1_epi16(128)), _mm_set1_epi16(257));
}
#endif

// Mixes a colour into some pixels of a row, as fast as possible.
static void paint(uint8_t *to, const uint8_t *mask, int width, uint32_t color, int opacity) {
    int x = 0;
#ifdef __SSE2__
    __m128i zero = _mm_setzero_si128(), all = _mm_set1_epi16(255);
    __m128i part = _mm_set1_epi16(opacity), ink = _mm_unpacklo_epi8(_mm_set1_epi32(color), zero);
    for (; x + 4 <= width; x += 4) {
        uint32_t four;
        memcpy(&four, mask + x, 4);
        if (!four) continue;
        __m128i *out = (__m128i *) (to + 4 * x);
        if (four == UINT32_MAX && opacity == 255) {
            _mm_storeu_si128(out, _mm_set1_epi32(color));
            continue;
        }
        __m128i alpha = _mm_cvtsi32_si128(four), old = _mm_loadu_si128(out);
        alpha = _mm_unpacklo_epi8(alpha, alpha);
        alpha = _mm_unpacklo_epi16(alpha, alpha);
        __m128i a[2] = {_mm_unpacklo_epi8(alpha, zero), _mm_unpackhi_epi8(alpha, zero)};
        __m128i p[2] = {_mm_unpacklo_epi8(old, zero), _mm_unpackhi_epi8(old, zero)};
        for (int i = 0; i < 2; i++) {
            if (opacity < 255) a[i] = divide(_mm_mullo_epi16(a[i], part));
            __m128i rest = _mm_mullo_epi16(p[i], _mm_sub_epi16(all, a[i]));
            p[i] = divide(_mm_add_epi16(_mm_mullo_epi16(ink, a[i]), rest));
        }
        _mm_storeu_si128(out, _mm_packus_epi16(p[0], p[1]));
    }
#endif
    for (; x < width; x++) {
        unsigned alpha = (mask[x] * opacity + 127) / 255;
        for (int i = 0; i < 4; i++) {
            unsigned c = color >> 8 * i & 255;
            to[4 * x + i] = (c * alpha + to[4 * x + i] * (255 - alpha) + 127) / 255;
        }
    }
}

typedef struct {
    int x, y, w, h;
} Area;

static double measure(const char *script, const char *fonts, int with_picture) {
    double best = 1e9;
    for (int round = 0; round < ROUNDS; round++) {
        ASS_Library *lib = ass_library_init();
        ass_set_message_cb(lib, quiet, NULL);
        ass_set_fonts_dir(lib, fonts);
        ASS_Renderer *r = ass_renderer_init(lib);
        ass_set_frame_size(r, WIDTH, HEIGHT);
        ass_set_storage_size(r, WIDTH, HEIGHT);
        ass_set_fonts(r, NULL, "Liberation Sans", ASS_FONTPROVIDER_NONE, NULL, 0);
        ASS_Track *track = ass_read_file(lib, script, NULL);
        if (!track) exit(1);
        uint8_t *pixels = calloc(WIDTH * HEIGHT, 4);
        Area *painted = NULL;
        size_t count = 0, room = 0;

        double start = now();
        for (int i = 0; i < PICTURES; i++) {
            int change;
            ASS_Image *image = ass_render_frame(r, track, i * 1000 / 24, &change);
            if (!with_picture || !change) continue;
            // Only what was there before has to be cleared.
            for (size_t k = 0; k < count; k++)
                for (int y = 0; y < painted[k].h; y++)
                    memset(pixels + 4 * ((painted[k].y + y) * WIDTH + painted[k].x), 0,
                           4 * painted[k].w);
            for (count = 0; image; image = image->next) {
                if (count == room) painted = realloc(painted, (room = 2 * room + 64) * sizeof(Area));
                painted[count++] = (Area) {image->dst_x, image->dst_y, image->w, image->h};
                uint32_t c = image->color;
                uint32_t color = c >> 24 | (c >> 16 & 255) << 8 | (c >> 8 & 255) << 16 | 255u << 24;
                for (int y = 0; y < image->h; y++)
                    paint(pixels + 4 * ((image->dst_y + y) * WIDTH + image->dst_x),
                          image->bitmap + y * image->stride, image->w, color, 255 - (c & 255));
            }
        }
        double time = (now() - start) / PICTURES;
        if (time < best) best = time;
        free(painted);
        free(pixels);
        ass_free_track(track);
        ass_renderer_done(r);
        ass_library_done(lib);
    }
    return best;
}

int main(int argc, char **argv) {
    if (argc != 3) {
        fprintf(stderr, "usage: libass_speed SCRIPT FONTS\n");
        return 1;
    }
    printf("%.4f ", measure(argv[1], argv[2], 0));
    printf("%.4f\n", measure(argv[1], argv[2], 1));
    return 0;
}
