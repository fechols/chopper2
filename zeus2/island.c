/* The same file interface as baked.rs on the older consoles. Only the
 * requested blocks cross into Wasm. The console checks each Zstd checksum
 * and baked.rs compares the trailer to the index baked into this build. */
#include <stdint.h>
#include <string.h>
#include <web.h>
#include "await.h"

static const char island[] = "island-v1.zst";

int32_t file_open(const char *name, uint32_t n)
{
    return n == sizeof island - 1 && !memcmp(name, island, n) ? 1 : -1;
}

int32_t file_stat(uint32_t file, uint64_t *to)
{
    if (file != 1) return -1;
    int64_t size = await_number(fetchByteLength(island));
    if (size < 0) return -1;
    to[1] = size;
    return 0;
}

int32_t file_read(uint32_t file, uint64_t at, void *to, uint32_t n)
{
    if (file != 1) return -1;
    WebBuffer bytes = await_buffer(fetchRange(island, at, n));
    if (!bytes) return -1;
    size_t got = webBufferRead(bytes, 0, to, n);
    webBufferRelease(bytes);
    return (int32_t)got;
}

/* The packed block goes from the cartridge to the decoder inside the
 * console. Only the decoded bytes are copied into this rank. */
int32_t zstd_decompress_file(uint32_t file, uint64_t at, uint32_t n, void *out, uint32_t room)
{
    if (file != 1) return -1;
    WebBuffer packed = await_buffer(fetchRange(island, at, n));
    if (!packed) return -1;
    WebBuffer block = webBufferSize(packed) == n ? await_buffer(decompressArrayBuffer(COMPRESSION_FORMAT_ZSTD, packed)) : 0;
    webBufferRelease(packed);
    if (!block) return -1;
    bool whole = webBufferSize(block) == room && webBufferRead(block, 0, out, room) == room;
    webBufferRelease(block);
    return whole ? (int32_t)room : -1;
}
