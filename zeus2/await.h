/* Zeus 2 settles an operation on a later turn of the rank's event loop.
 * Startup, the island's block reads and a saved preference have nothing
 * else to do meanwhile, so they turn the loop here. The loop does not
 * nest: never call these from a promise callback. */
#ifndef CHOPPER_AWAIT_H
#define CHOPPER_AWAIT_H
#include <stdint.h>
#include <stdlib.h>
#include <web.h>

static inline WebPromise await(WebPromise p)
{
    static int32_t never;
    while (webPromiseGetState(p) == WEB_PENDING) {
        webProcessEvents();
        if (webPromiseGetState(p) == WEB_PENDING) __builtin_wasm_memory_atomic_wait32(&never, 0, 50000);
    }
    return p;
}

/* An owned buffer, or 0 if the operation failed. */
static inline WebBuffer await_buffer(WebPromise p)
{
    const WebBuffer b = webPromiseTakeBuffer(await(p));
    webPromiseRelease(p);
    return b;
}

static inline int64_t await_number(WebPromise p)
{
    const int64_t n = webPromiseGetState(await(p)) == WEB_FULFILLED ? (int64_t)webPromiseGetNumber(p) : -1;
    webPromiseRelease(p);
    return n;
}

/* The whole result in the game's memory, for free(). */
static inline void *await_bytes(WebPromise p, size_t *size)
{
    const WebBuffer b = await_buffer(p);
    void *bytes = NULL;
    *size = b ? webBufferSize(b) : 0;
    if (b && (bytes = malloc(*size ? *size : 1)) && webBufferRead(b, 0, bytes, *size) != *size) {
        free(bytes);
        bytes = NULL;
    }
    webBufferRelease(b);
    return bytes;
}
#endif
