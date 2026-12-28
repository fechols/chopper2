/* One cursor on the flight rank. The presenter must never wait for a
 * future sample: with a single rank the frame callback drains the feed. */
static void pump(void);
static InputTick sample;
static uint64_t gaps;
static bool queued, suspended;

/* A pause clears history and puts one hidden tick in the sequence.
 * Ordinary scheduling delays preserve keyboard events. */
enum { PAUSE_PORT = 14 };
static void suspend_input(void)
{
    suspended = true;
    if (roles() > 1) turboTrySend(0, PAUSE_PORT, &suspended, sizeof suspended);
}

static bool resumed(void)
{
    if (roles() > 1)
        return turboTryRecv(1, PAUSE_PORT, &suspended, sizeof suspended, NULL) == TURBO_OK;
    bool result = suspended;
    suspended = false;
    return result;
}

static void release_controls(void)
{
    atomic_store(&key_bits, 0);
    mouse_x = mouse_y = 0;
    mouse_buttons = lift = 0;
    steering = false;
    exitPointerLock();
}

/* Loading the island or restarting a flight can take longer than the
 * history. Only the current state belongs to the new flight. */
void zp_init(void)
{
    queued = false;
    resumed();
    release_controls();
    while (readInputTick(&sample)) queued = true;
}

/* The name of the controller last used, or else of the first connected
 * (the console gives SDL's), without a terminator. Returns its length. */
uint32_t zp_pad_name(char *to, uint32_t room)
{
    const Gamepad *pad = NULL;
    if (pad_used >= 0 && sample.gamepads[pad_used].connected) pad = &sample.gamepads[pad_used];
    for (int i = 0; !pad && i < GAMEPADS; i++)
        if (sample.gamepads[i].connected) pad = &sample.gamepads[i];
    if (!pad) return 0;
    uint32_t n = 0;
    while (n < room && n < sizeof pad->id && pad->id[n]) to[n] = pad->id[n], n++;
    return n;
}

double sample_ms(void) { return sample.timestamp; }
uint64_t sample_number(void) { return sample.sequence; }
uint64_t sample_gaps(void) { return gaps; }

uint32_t zp_poll(int16_t *pads, uint32_t *keys)
{
    const uint64_t before = sample.sequence;
    const double previous = sample.timestamp;
    /* With several ranks this one never returns to the frame loop. Its
     * rumble and pointer lock requests are settled and freed here. */
    pump();
    if (queued) {
        queued = false;
    } else {
        if (roles() == 1) {
            if (!readInputTick(&sample)) return UINT32_MAX;
        } else if (!waitInputTick(&sample)) {
            quit(0);
        }
        if (before && sample.sequence != before + 1) {
            /* Never replay stale input. Retain held keys across short
             * sampling delays, but clear them if history was discarded. */
            bool pause = resumed();
            if (!pause) gaps += sample.sequence - before - 1;
            if (pause || sample.timestamp - previous >= 1000) release_controls();
        }
    }
    for (uint32_t i = 0; i < sample.eventCount; ++i) {
        const Event *e = &sample.events[i];
        switch (e->type) {
        case EVENT_KEYDOWN: case EVENT_KEYUP: on_key(e); break;
        case EVENT_POINTERMOVE: case EVENT_POINTERDOWN: case EVENT_POINTERUP: on_pointer(e); break;
        case EVENT_WHEEL: on_wheel(e); break;
        default: break;
        }
    }
    *keys = atomic_load(&key_bits);
    return read_pads(sample.gamepads, pads);
}
