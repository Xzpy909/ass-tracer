// Prints what libass reads from a script, in the format of examples/fields.rs.
// cc tools/libass_dump.c -o target/libass_dump $(pkg-config --cflags --libs libass)
#include <ass/ass.h>
#include <stdio.h>

static void quiet(int level, const char *fmt, va_list va, void *data) {}

int main(int argc, char **argv) {
    ASS_Library *lib = ass_library_init();
    ass_set_message_cb(lib, quiet, NULL);
    ASS_Track *t = argc > 1 ? ass_read_file(lib, argv[1], NULL) : NULL;
    if (!t) return 1;
    printf("info %d %d %d %d\n", t->PlayResX, t->PlayResY, t->WrapStyle, t->ScaledBorderAndShadow);
    // Style 0 is libass's own fallback.
    for (int i = 1; i < t->n_styles; i++) {
        ASS_Style *s = &t->styles[i];
        printf("style %s|%s|%.3f|%08x|%08x|%08x|%08x|%d|%d|%d|%d|%.3f|%.3f|%.3f|%.3f|%d|%.3f|%.3f|%d|%d|%d|%d\n",
               s->Name, s->FontName, s->FontSize, s->PrimaryColour, s->SecondaryColour,
               s->OutlineColour, s->BackColour, s->Bold, s->Italic, s->Underline, s->StrikeOut,
               s->ScaleX, s->ScaleY, s->Spacing, s->Angle, s->BorderStyle, s->Outline, s->Shadow,
               s->Alignment, s->MarginL, s->MarginR, s->MarginV);
    }
    for (int i = 0; i < t->n_events; i++) {
        ASS_Event *e = &t->events[i];
        printf("event %d|%lld|%lld|%s|%s|%d|%d|%d|%s|%s\n", e->Layer, e->Start, e->Duration,
               t->styles[e->Style].Name, e->Name, e->MarginL, e->MarginR, e->MarginV, e->Effect, e->Text);
    }
}
