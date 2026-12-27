/* The game's Postcard endpoints each own one request and its buffer.
 * Use a posted send even for small visual updates so a busy display
 * cannot accumulate obsolete pictures. */
#include <turbo.h>
#include <web.h>

static int check(int rc)
{
    /* The player interrupts parked ranks when the cartridge is closed.
     * Do not turn an orderly shutdown into a failed Rust assertion. */
    if (rc == TURBO_CLOSED) windowClose();
    return rc;
}

int msg_send(unsigned peer, unsigned port, const void *bytes, unsigned size)
{
    return check(turboSend(peer, port, bytes, size));
}
int msg_offer(unsigned peer, unsigned port, const void *bytes, unsigned size)
{
    return check(turboISend(peer, port, bytes, size));
}
int msg_receive(unsigned peer, unsigned port, void *bytes, unsigned size)
{
    return check(turboIRecv(peer, port, bytes, size));
}
int msg_complete(int request, int wait)
{
    turboStatus status;
    int result = wait ? turboRequestWait(request, &status) : turboTest(request, &status);
    return result ? check(result) : (int)status.size;
}
int msg_cancel(int request) { return turboCancel(request); }
