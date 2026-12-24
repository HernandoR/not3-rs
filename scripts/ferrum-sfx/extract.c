// Linux ELF, statically linked with the official Zstandard single-file decoder.
// Only write to stdout. The launcher owns verification, paths and installation.
#include <stdio.h>
#include <string.h>
#include <zstd.h>

__asm__(".pushsection .rodata\n"
        "payload: .incbin \"payload.zst\"\n"
        ".incbin \"LICENSE\"\n"
        ".byte 0\n"
        ".popsection\n");
extern const unsigned char payload[];

static int extract(ZSTD_DStream *stream) {
    static unsigned char buffer[128 * 1024];
    ZSTD_inBuffer input = {payload, PAYLOAD_SIZE, 0};
    size_t written = 0;
    if (ZSTD_isError(ZSTD_initDStream(stream))) return 1;
    for (;;) {
        ZSTD_outBuffer output = {buffer, sizeof(buffer), 0};
        size_t before = input.pos;
        size_t remaining = ZSTD_decompressStream(stream, &output, &input);
        if (ZSTD_isError(remaining) || output.pos > OUTPUT_SIZE - written ||
            fwrite(buffer, 1, output.pos, stdout) != output.pos) return 1;
        written += output.pos;
        if (remaining == 0)
            return input.pos != input.size || written != OUTPUT_SIZE || fflush(stdout) != 0;
        if (before == input.pos && output.pos == 0) return 1;
    }
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--license") == 0)
        return fputs((const char *)payload + PAYLOAD_SIZE, stdout) == EOF;
    if (argc != 2 || strcmp(argv[1], "--stdout") != 0) {
        fputs("Usage: ferrum.sfx --stdout > ferrum\n       ferrum.sfx --license\n", stderr);
        return 2;
    }
    ZSTD_DStream *stream = ZSTD_createDStream();
    if (!stream) return 1;
    int result = extract(stream);
    ZSTD_freeDStream(stream);
    return result;
}
