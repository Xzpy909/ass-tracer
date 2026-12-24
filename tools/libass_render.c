// Draws one moment of a script with libass, in the format of examples/render.rs.
// cc -O2 tools/libass_render.c -o target/libass_render $(pkg-config --cflags --libs libass)
#include <ass/ass.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void quiet(int level, const char *fmt, va_list va, void *data) {}

int main(int argc, char **argv) {
    if (argc != 7) {
        fprintf(stderr, "usage: libass_render SCRIPT MILLISECONDS WIDTH HEIGHT FONTS OUTPUT.ppm\n");
        return 1;
    }
    int w = atoi(argv[3]), h = atoi(argv[4]);
    ASS_Library *lib = ass_library_init();
    ass_set_message_cb(lib, quiet, NULL);
    ass_set_fonts_dir(lib, argv[5]);
    ass_set_extract_fonts(lib, 1);
    ASS_Renderer *r = ass_renderer_init(lib);
    ass_set_frame_size(r, w, h);
    ass_set_fonts(r, NULL, "Liberation Sans", ASS_FONTPROVIDER_NONE, NULL, 0);
    ASS_Track *t = ass_read_file(lib, argv[1], NULL);
    if (!t) return 1;
    unsigned char *px = malloc(w * h * 3);
    memset(px, 128, w * h * 3);
    for (ASS_Image *i = ass_render_frame(r, t, atoll(argv[2]), NULL); i; i = i->next) {
        int c[3] = {i->color >> 24, i->color >> 16 & 255, i->color >> 8 & 255};
        int opacity = 255 - (i->color & 255);
        for (int y = 0; y < i->h; y++)
            for (int x = 0; x < i->w; x++) {
                int a = (i->bitmap[y * i->stride + x] * opacity + 127) / 255;
                unsigned char *p = px + ((i->dst_y + y) * w + i->dst_x + x) * 3;
                for (int k = 0; k < 3; k++) p[k] = (c[k] * a + p[k] * (255 - a) + 127) / 255;
            }
    }
    FILE *f = fopen(argv[6], "wb");
    if (!f) return 1;
    fprintf(f, "P6\n%d %d\n255\n", w, h);
    fwrite(px, 3, w * h, f);
    return fclose(f) != 0;
}
