/* The same file interface as baked.rs on the older consoles. Only the
 * requested blocks cross into Wasm. The SDK checks each Zstd checksum
 * and baked.rs compares the trailer to the index baked into this build. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <web.h>

static const char island[] = "island-v1.zst";

int32_t file_open(const char *name, uint32_t n)
{
    return n == sizeof island - 1 && !memcmp(name, island, n) ? 1 : -1;
}

int32_t file_stat(uint32_t file, uint64_t *to)
{
    int64_t size = fetchByteLength(island);
    if (file != 1 || size < 0) return -1;
    to[1] = size;
    return 0;
}

int32_t file_read(uint32_t file, uint64_t at, void *to, uint32_t n)
{
    return file == 1 ? (int32_t)fetchRange(island, at, to, n) : -1;
}

int32_t zstd_decompress_file(uint32_t file, uint64_t at, uint32_t n, void *out, uint32_t room)
{
    void *bytes = malloc(n);
    if (!bytes) return -1;
    size_t decoded = 0;
    void *block = NULL;
    if (file_read(file, at, bytes, n) == (int32_t)n)
        block = decompressArrayBuffer(COMPRESSION_FORMAT_ZSTD, bytes, n, &decoded);
    free(bytes);
    if (!block || decoded != room) {
        free(block);
        return -1;
    }
    memcpy(out, block, room);
    free(block);
    return (int32_t)room;
}
