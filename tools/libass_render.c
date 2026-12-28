// Draws moments of a script with libass, in the format of examples/render.rs.
// cc -O2 tools/libass_render.c -o target/libass_render $(pkg-config --cflags --libs libass)
#include <ass/ass.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void quiet(int level, const char *fmt, va_list va, void *data) {}

int main(int argc, char **argv) {
    if (argc < 7) {
        fprintf(stderr, "usage: libass_render SCRIPT WIDTH HEIGHT FONTS OUTPUT MILLISECONDS...\n"
                        "The pictures are called OUTPUT-MILLISECONDS.ppm.\n");
        return 1;
    }
    int w = atoi(argv[2]), h = atoi(argv[3]);
    ASS_Library *lib = ass_library_init();
    ass_set_message_cb(lib, quiet, NULL);
    ass_set_fonts_dir(lib, argv[4]);
    ass_set_extract_fonts(lib, 1);
    ASS_Renderer *r = ass_renderer_init(lib);
    ass_set_frame_size(r, w, h);
    ass_set_fonts(r, NULL, "Liberation Sans", ASS_FONTPROVIDER_NONE, NULL, 0);
    ASS_Track *t = ass_read_file(lib, argv[1], NULL);
    if (!t) return 1;
    unsigned char *px = malloc(w * h * 3);
    for (int n = 6; n < argc; n++) {
        memset(px, 128, w * h * 3);
        for (ASS_Image *i = ass_render_frame(r, t, atoll(argv[n]), NULL); i; i = i->next) {
            int c[3] = {i->color >> 24, i->color >> 16 & 255, i->color >> 8 & 255};
            int opacity = 255 - (i->color & 255);
            for (int y = 0; y < i->h; y++)
                for (int x = 0; x < i->w; x++) {
                    int a = (i->bitmap[y * i->stride + x] * opacity + 127) / 255;
                    unsigned char *p = px + ((i->dst_y + y) * w + i->dst_x + x) * 3;
                    for (int k = 0; k < 3; k++) p[k] = (c[k] * a + p[k] * (255 - a) + 127) / 255;
                }
        }
        char name[4096];
        snprintf(name, sizeof(name), "%s-%s.ppm", argv[5], argv[n]);
        FILE *f = fopen(name, "wb");
        if (!f) return 1;
        fprintf(f, "P6\n%d %d\n255\n", w, h);
        fwrite(px, 3, w * h, f);
        if (fclose(f)) return 1;
    }
    return 0;
}
