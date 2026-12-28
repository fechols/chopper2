/* Zeus 2 runs each game rank in a private WASM instance. */
#include <turbo.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <web.h>
#include <webaudio.h>
#include "await.h"

/* The game's (src/lib.rs, src/display.rs). */
void start(bool last_provoking_vertex);
uint32_t draw(bool queue_busy);
char *languages(void);

/* A wait on nothing: the thread sleeps as a web worker does, in Atomics.wait. */
static void nap(double ms)
{
    static int32_t never;
    if (ms > 0) __builtin_wasm_memory_atomic_wait32(&never, 0, (int64_t)(ms * 1e6));
}

uint32_t role(void) { return turboRank(); }
uint32_t roles(void) { return turboCount(); }
void render_delay(uint32_t ms) { nap(ms); }
/* How far start-up is, for the bar under the console's mark. */
void loading(float part) { zeusLoadingProgress(part); }
double micros(void) { return performanceNow() * 1000; }
void log_line(const char *p, size_t n)
{
    fwrite(p, 1, n, stdout);
    fflush(stdout);
}
_Noreturn void quit(int code)
{
    if (code) fprintf(stderr, "Chopper 2: exit %d\n", code);
    windowClose();
    for (;;) nap(1000);
}

/* ---- Controls ---- */
static _Atomic uint32_t key_bits;
static _Atomic bool hidden;
static _Atomic int hold; /* the sound: 0 filling, 1 playing, 2 held */
static pthread_mutex_t mouse_lock = PTHREAD_MUTEX_INITIALIZER;
static float mouse_x, mouse_y;
static int mouse_buttons, lift;
static bool steering;

static int key_index(uint32_t code)
{
    static const uint16_t keys[] = { KeyW, KeyS, KeyA, KeyD, KeyZ, KeyC, KeyR, KeyF, Space, ShiftLeft, ControlLeft, KeyE, KeyQ, Tab,
                                     KeyH, Backspace, KeyN, KeyP, 0, KeyT, KeyG, KeyM, ArrowUp, ArrowDown, ArrowLeft, ArrowRight, Enter };
    if (code == ShiftRight) code = ShiftLeft;
    if (code == ControlRight) code = ControlLeft;
    for (unsigned i = 0; i < sizeof keys / sizeof *keys; i++)
        if (keys[i] == code) return (int)i;
    return -1;
}
static void on_key(const Event *e)
{
    const int i = key_index(e->keyboard.code);
    if (i < 0) return;
    if (e->type == EVENT_KEYDOWN)
        atomic_fetch_or(&key_bits, 1u << i);
    else
        atomic_fetch_and(&key_bits, ~(1u << i));
}
static float limit(float v) { return v > 400 ? 400 : v < -400 ? -400 : v; }
static void on_pointer(const Event *e)
{
    if (e->pointer.pointerType != POINTER_MOUSE) return;
    pthread_mutex_lock(&mouse_lock);
    if (e->type == EVENT_POINTERDOWN) {
        steering = true;
        webPromiseRelease(requestPointerLock());
        if (e->pointer.buttons & 4) mouse_x = mouse_y = 0;
    }
    if (steering && e->type == EVENT_POINTERMOVE) {
        mouse_x = limit(mouse_x + e->pointer.movementX);
        mouse_y = limit(mouse_y + e->pointer.movementY);
    }
    mouse_buttons = steering ? e->pointer.buttons : 0;
    pthread_mutex_unlock(&mouse_lock);
}
static void on_wheel(const Event *e)
{
    pthread_mutex_lock(&mouse_lock);
    lift = e->wheel.deltaY > 0 ? 30 : e->wheel.deltaY < 0 ? -30 : 0;
    pthread_mutex_unlock(&mouse_lock);
}
static int16_t stick(double v) { return (int16_t)(v * 32767 + (v < 0 ? -0.5 : 0.5)); }

/* The controller last used (-1: none yet), whose buttons the hints name. */
static int pad_used = -1;
static uint32_t read_pads(const Gamepad *all, int16_t *pads)
{
    uint32_t n = 0;
    for (int i = 0; i < GAMEPADS; i++) {
        const Gamepad *p = &all[i];
        if (!p->connected) continue;
        uint32_t mask = 0;
        for (int j = 0; j < 16; j++) mask |= (uint32_t)p->buttons[j].pressed << j;
        int16_t *to = pads + 7 * n++;
        for (int a = 0; a < 4; a++) to[a] = stick(p->axes[a]);
        to[4] = stick(p->buttons[6].value), to[5] = stick(p->buttons[7].value);
        to[6] = (int16_t)(mask >> 12 | (mask & 63) << 4 | (mask & 512) << 1 | (mask & 256) << 3 | (mask & 3072) << 2);
        bool used = mask != 0;
        for (int a = 0; a < 6; a++) used |= to[a] > 16384 || to[a] < -16384;
        if (used) pad_used = i;
    }
    pthread_mutex_lock(&mouse_lock);
    if (mouse_x || mouse_y || mouse_buttons || lift) {
        int16_t *to = pads + 7 * n++;
        to[0] = stick(mouse_x / 400), to[1] = stick(mouse_y / 400), to[2] = 0;
        to[3] = stick(lift > 0 ? 1 : lift < 0 ? -1 : 0), to[4] = 0;
        to[5] = mouse_buttons & 1 ? 32767 : 0, to[6] = mouse_buttons & 2 ? 512 : 0;
        lift -= lift > 0 ? 1 : lift < 0 ? -1 : 0;
    }
    pthread_mutex_unlock(&mouse_lock);
    return n;
}
#include "input.h"
void zp_rumble(uint32_t low, uint32_t high, uint32_t ms)
{
    const GamepadEffectParameters p = { .duration = ms, .strongMagnitude = low / 65535.0, .weakMagnitude = high / 65535.0 };
    for (int i = 0; i < GAMEPADS; i++) webPromiseRelease(gamepadPlayEffect(i, GAMEPAD_EFFECT_DUAL_RUMBLE, &p));
}

/* The player's choices, kept in the cartridge's private files. */
static const char *const prefs[] = { "language.txt", "fps.txt", "voice.txt" };
uint32_t zp_load(uint32_t i, void *to)
{
    const WebBuffer saved = await_buffer(getFile(prefs[i]));
    const size_t n = saved ? webBufferRead(saved, 0, to, 8) : 0;
    webBufferRelease(saved);
    return (uint32_t)n;
}
/* Returns once the console has committed the file. */
int32_t zp_choose(uint32_t i, const void *value, uint32_t n)
{
    const WebBuffer bytes = webBufferCopy(value, n);
    const WebPromise write = createWritable(prefs[i], bytes);
    webBufferRelease(bytes);
    const bool kept = webPromiseGetError(await(write)) == WEB_OK;
    webPromiseRelease(write);
    return kept;
}
char *game_languages(void) { return languages(); }

/* ---- Sound: the game's mix through a worklet, the score and the radio's
 * clips through Web Audio ---- */
enum { RING = 16384 };
static int16_t ring[RING][2];
static _Atomic uint32_t ring_read, ring_write, lost;
static WAAudioContext context;
static WAAudioNode bed;
static bool worklet_started;
static void start_worklet(void);
static void pump_radio(void);

/* A completion runs inside the event loop, where closing the window is
 * deferred until the loop returns. It leaves its failure here instead. */
static int broken;
static void pump(void)
{
    webProcessEvents();
    if (broken) quit(broken);
}

static bool process(const float *in, float *out, const WAAudioWorkletGlobalScope *scope, void *user)
{
    (void)in, (void)scope, (void)user;
    if (atomic_load(&hold) != 1) return true;
    const uint32_t r = atomic_load(&ring_read);
    uint32_t n = atomic_load(&ring_write) - r;
    if (n > 128) n = 128;
    for (uint32_t i = 0; i < n; i++) {
        const int16_t *s = ring[(r + i) & (RING - 1)];
        out[i] = s[0] / 32768.f, out[128 + i] = s[1] / 32768.f;
    }
    atomic_store(&ring_read, r + n);
    if (n < 128) {
        atomic_fetch_add(&lost, 128 - n);
        int playing_now = 1;
        atomic_compare_exchange_strong(&hold, &playing_now, 0);
    }
    return true;
}
uint32_t pcm(const int16_t (*samples)[2], size_t n)
{
    const uint32_t w = atomic_load(&ring_write), fill = w - atomic_load(&ring_read);
    if (fill + n <= RING) {
        for (size_t i = 0; i < n; i++) memcpy(ring[(w + i) & (RING - 1)], samples[i], 4);
        atomic_store(&ring_write, w + (uint32_t)n);
        int filling = 0;
        if (fill + n >= 7680 && atomic_compare_exchange_strong(&hold, &filling, 1)) {
            if (!worklet_started) {
                start_worklet();
                worklet_started = true;
            }
        }
    } else
        atomic_fetch_add(&lost, (uint32_t)n);
    /* A Turbo mixer spends its life in the command loop. Give Web Audio
     * a turn here even when this rank never returns to the frame loop. */
    pump();
    pump_radio();
    return atomic_load(&lost);
}
/* The console and the game can both own a pause. Resuming one must not
 * unfreeze the other, or drain the radio and PCM while the game sleeps. */
static pthread_mutex_t pause_lock = PTHREAD_MUTEX_INITIALIZER;
static bool menu_pause;
static void set_pause(bool console, bool held)
{
    pthread_mutex_lock(&pause_lock);
    bool before = menu_pause || atomic_load(&hidden);
    if (console) atomic_store(&hidden, held);
    else menu_pause = held;
    bool paused = menu_pause || atomic_load(&hidden);
    if (paused != before) {
        atomic_store(&hold, paused ? 2 : 0);
        webPromiseRelease(paused ? waAudioContextSuspend(context) : waAudioContextResume(context));
    }
    pthread_mutex_unlock(&pause_lock);
}
void pause_audio(bool held) { set_pause(false, held); }

static void visibility(const Event *event)
{
    bool suspended = event->type == EVENT_PAGEHIDE || documentHidden();
    if (suspended) {
        atomic_store(&key_bits, 0);
        pthread_mutex_lock(&mouse_lock);
        mouse_x = mouse_y = 0;
        mouse_buttons = lift = 0;
        steering = false;
        exitPointerLock();
        pthread_mutex_unlock(&mouse_lock);
    }
    /* The presenter receives visibility events. The mixer can already be
     * suspended by the game menu, in which case leave it suspended. */
    static bool resume;
    if (suspended) suspend_input();
    if (suspended && !resume) {
        resume = waBaseAudioContextGetState(context) == WAAudioContextState_Running;
        if (resume) webPromiseRelease(waAudioContextSuspend(context));
    } else if (!suspended && resume) {
        resume = false;
        webPromiseRelease(waAudioContextResume(context));
    }
}

/* A sound goes from the cartridge to the decoder inside the console.
 * The event loop keeps each promise alive until its callback. */
typedef void (*Decoded)(WAAudioBuffer buffer, void *user);
typedef struct {
    Decoded done;
    void *user;
    size_t bytes; /* expected, or 0 for a whole file */
} Sound;

static void decoded(WebPromise p, void *data)
{
    const Sound sound = *(Sound *)data;
    free(data);
    const WAAudioBuffer buffer = webPromiseTakeAudioBuffer(p);
    if (buffer) {
        sound.done(buffer, sound.user);
        return;
    }
    fprintf(stderr, "Chopper 2: decodeAudioData failed (%d)\n", (int)webPromiseGetError(p));
    broken = 4;
}

static void fetched(WebPromise p, void *data)
{
    const Sound *sound = data;
    const WebBuffer file = webPromiseTakeBuffer(p);
    const WebPromise work =
        file && (!sound->bytes || webBufferSize(file) == sound->bytes) ? waBaseAudioContextDecodeAudioData(context, file) : NULL;
    webBufferRelease(file);
    if (!webPromiseThen(work, decoded, data)) {
        fprintf(stderr, "Chopper 2: a sound is missing from the cartridge\n");
        free(data);
        broken = 4;
    }
    webPromiseRelease(work);
}

static void load_sound(WebPromise file, size_t bytes, Decoded done, void *user)
{
    Sound *sound = malloc(sizeof *sound);
    if (!sound) quit(4);
    *sound = (Sound){ done, user, bytes };
    if (!webPromiseThen(file, fetched, sound)) quit(4);
    webPromiseRelease(file);
}

static void load_clip(const char *name, Decoded done, void *user)
{
    load_sound(fetchArrayBuffer(name), 0, done, user);
}

/* Only the audio test cartridge waits for completions. */
static unsigned checking;
static void drain_checks(void)
{
    while (checking) {
        pump();
        if (checking) nap(0.2);
    }
}

static void checked_voice(WAAudioBuffer buffer, void *user)
{
    (void)user;
    if (!waAudioBufferGetLength(buffer) || waAudioBufferGetNumberOfChannels(buffer) != 1 ||
        waAudioBufferGetSampleRate(buffer) != 48000) broken = 4;
    waRelease(buffer);
    --checking;
}

void check_voice(const char *name)
{
    load_clip(name, checked_voice, NULL);
    if (++checking == 16) drain_checks();
}

#include "music.h"
#include "radio.h"

/* Keep one sentence decoding at a time. Each part has its own destination,
 * so callback order cannot change the order of the words. */
typedef struct Speech {
    struct Speech *next;
    char names[512];
    WAAudioBuffer clips[32];
    unsigned count;
    bool onboard, cancelled;
} Speech;
static Speech *first_line, *last_line;

static void received_clip(WAAudioBuffer buffer, void *user)
{
    *(WAAudioBuffer *)user = buffer;
}

/* Called with the game paused, when turning speech off or changing flights. */
void stop_speech(void)
{
    /* Pending decode callbacks still own pointers into the first line. */
    for (Speech *line = first_line; line; line = line->next) line->cancelled = true;
    const double now = waBaseAudioContextGetCurrentTime(context);
    if (radio_free <= now) return;
    radio_free = 0;
    const WAAudioParam under = waGainNodeGetGain(bed);
    waAudioParamCancelScheduledValues(under, now);
    waAudioParamSetValueAtTime(under, 1, now);
    /* Scheduled sources can finish silently on the old, disconnected graph. */
    waAudioNodeDisconnect(voices);
    waRelease(voices);
    waRelease(radio_in);
    waRelease(noise_in);
    init_radio();
}

static void schedule_speech(const Speech *line)
{
    static bool heard;
    if (!heard) puts("Chopper 2: radio clips decoded");
    heard = true;
    /* Fit the click and hiss inside the existing scheduling lead. The
     * compressor looks ahead three 128-frame quanta at 48 kHz. */
    const double lead = line->onboard ? 0 : 0.080;
    const double delay = line->onboard ? 0 : 0.008;
    const double start = fmax(radio_free, waBaseAudioContextGetCurrentTime(context) + 0.4 - lead);
    const WAAudioParam under = waGainNodeGetGain(bed);
    /* Cancel a pending release if the next call follows immediately. */
    waAudioParamCancelScheduledValues(under, start - 0.05);
    waAudioParamSetTargetAtTime(under, 0.6f, start - 0.05, 0.02);
    double at = start + lead - delay;
    for (unsigned i = 0; i < line->count; i++) {
        if (i) at += 0.03;
        const WAAudioNode node = waBaseAudioContextCreateBufferSource(context);
        waAudioBufferSourceNodeSetBuffer(node, line->clips[i]);
        waAudioNodeConnect(node, line->onboard ? voices : radio_in, 0, 0);
        waAudioScheduledSourceNodeStart(node, at);
        at += waAudioBufferGetDuration(line->clips[i]);
        waRelease(node);
    }
    const double end = line->onboard ? at : receiver_noise(start, at + delay + 0.070, false);
    waAudioParamSetTargetAtTime(under, 1, end, 0.02);
    radio_free = end + 0.03;
}

static void pump_radio(void)
{
    Speech *line = first_line;
    if (!line) return;
    if (!line->count && !line->cancelled) {
        for (char *name = strtok(line->names, " "); name; name = strtok(NULL, " ")) {
            if (line->count >= 32) quit(4);
            load_clip(name, received_clip, &line->clips[line->count++]);
        }
    }
    for (unsigned i = 0; i < line->count; i++)
        if (!line->clips[i]) return;

    if (!line->cancelled) schedule_speech(line);
    for (unsigned i = 0; i < line->count; i++) waRelease(line->clips[i]);
    first_line = line->next;
    if (!first_line) last_line = NULL;
    free(line);
}

static void start_worklet(void)
{
    const WAAudioWorkletNodeOptions options = { .numberOfInputs = 0, .numberOfOutputs = 1, .channelCount = 2, .outputChannelCount = 2 };
    waAudioNodeConnect(waAudioWorkletNodeCreate(context, &options, process, NULL), bed, 0, 0);
}

static void audio_init(void)
{
    context = waAudioContextCreate();
    bed = waBaseAudioContextCreateGain(context);
    waAudioNodeConnect(bed, waBaseAudioContextGetDestination(context), 0, 0);
    init_radio();
}

void voice(const char *names, size_t n, bool onboard)
{
    if (!n) return;
    Speech *line = calloc(1, sizeof *line);
    if (!line || n >= sizeof line->names) quit(4);
    memcpy(line->names, names, n);
    line->onboard = onboard;
    if (last_line) last_line->next = line;
    else first_line = line;
    last_line = line;
}

/* Audio test cartridge only. Measure the actual receiver output, including
 * the gap between a two-clip call and the speech-off cue that follows it. */
static float rms(const float *samples, int ms)
{
    float sum = 0;
    for (int i = 0; i < 48 * ms; ++i) sum += samples[i] * samples[i];
    return sqrtf(sum / (48 * ms));
}

void finish_voice_checks(void)
{
    drain_checks();
    const WAAudioNode meter = waBaseAudioContextCreateAnalyser(context);
    enum { FRAMES = 32768 };
    waAnalyserNodeSetFftSize(meter, FRAMES);
    waAudioNodeConnect(voices, meter, 0, 0);
    const char call[] = "voice/good/we-took.opus voice/good/depot-cedar.opus";
    voice(call, sizeof call - 1, false);
    while (first_line) {
        pump();
        pump_radio();
        nap(1);
    }
    const double end = radio_free - 0.030;
    radio_squelch();
    while (waBaseAudioContextGetCurrentTime(context) < radio_free + 0.04) nap(1);

    /* Locate the tail's end in the analyser history on the audio clock. */
    float samples[FRAMES];
    int offset = FRAMES - (int)((waBaseAudioContextGetCurrentTime(context) - end) * 48000);
    waAnalyserNodeGetFloatTimeDomainData(meter, samples, FRAMES);
    waRelease(meter);
    if (offset < 48 * 400 || offset + 48 * 80 > FRAMES) quit(4);
    const float *close = samples + offset;
    float speech = rms(close - 48 * 400, 200);
    float tail = rms(close - 48 * 55, 45);
    float gap = rms(close + 48 * 10, 10);
    float cue = rms(close + 48 * 40, 40);
    printf("radio: speech %.5f, tail %.5f, gap %.5f, quiet cue %.5f RMS\n", speech, tail, gap, cue);
    if (!(speech > tail && tail > cue && cue > 0.001f && gap < 0.0001f)) quit(4);
}

void single_frame(void);
static void frame(double ms)
{
    (void)ms;
    if (roles() == 1) single_frame();
    else draw(false);
    requestAnimationFrame(frame);
}

int main(void)
{
    const unsigned rank = role(), count = roles();
    const unsigned presenter = count > 1 ? 1 : 0, mixer = count > 2 ? 2 : 0;
    if (rank == 0) {
        if (turboSetFrameRank(presenter)) quit(2);
        navigatorLanguage(languages(), 127);
        printf("Turbo: %u ranks, presenter %u, mixer %u, input %u Hz\n", count, presenter, mixer, INPUT_HZ);
    }
    /* Only the SDK worklet shares the mixer's memory. A device handle
     * can be used on another rank, unlike a pointer into guest memory. */
    const unsigned audio_port = 13;
    if (rank == mixer) {
        audio_init();
        if (presenter != mixer && turboSend(presenter, audio_port, &context, sizeof context)) quit(3);
    }
    if (rank == presenter) {
        if (presenter != mixer && turboRecv(mixer, audio_port, &context, sizeof context, NULL)) quit(3);
        addEventListener(EVENT_VISIBILITYCHANGE, visibility);
        addEventListener(EVENT_PAGEHIDE, visibility);
    }
    start(false);
    if (rank == presenter) requestAnimationFrame(frame);
    return 0;
}
