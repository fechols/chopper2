/* Included in host.c on the mixer rank. Only a few half-second links need
 * to be live at once. All timing follows the Web Audio clock, including
 * suspension by the pause menu. */
typedef struct { uint32_t end, frames; } Link;
static struct {
    char path[32];
    Link *links;
    size_t count, at;
    WAAudioNode gain;
    WAAudioBuffer ready;
    bool pending;
    double next, fade_end;
} track;

static void open_track(uint32_t take)
{
    char index[32];
    snprintf(track.path, sizeof track.path, "music/%02u-%c.opus", take / 2 + 1, 'a' + take % 2);
    snprintf(index, sizeof index, "music/%02u-%c.idx", take / 2 + 1, 'a' + take % 2);
    size_t bytes = 0;
    track.links = await_bytes(fetchArrayBuffer(index), &bytes);
    track.count = bytes / sizeof(Link);
    if (!track.links || !track.count || bytes % sizeof(Link) ||
        track.links[track.count - 1].end != await_number(fetchByteLength(track.path))) quit(4);
    track.at = 0;
}

static void submit_link(size_t at, Decoded done)
{
    uint32_t offset = at ? track.links[at - 1].end : 0;
    Link *link = &track.links[at];
    size_t bytes = link->end - offset;
    if (!bytes || bytes > 24576) quit(4);
    load_sound(fetchRange(track.path, offset, bytes), bytes, done, link);
}

/* Runs inside the event loop. See `broken`. */
static void validate_link(WAAudioBuffer buffer, Link *link)
{
    uint32_t frames = waAudioBufferGetLength(buffer);
    if (frames != link->frames || waAudioBufferGetNumberOfChannels(buffer) != 2 ||
        waAudioBufferGetSampleRate(buffer) != 48000) {
        fprintf(stderr, "%s link %zu: decoded %u frames, expected %u\n",
                track.path, (size_t)(link - track.links) + 1, frames, link->frames);
        broken = 4;
    }
}

static void received_link(WAAudioBuffer buffer, void *user)
{
    validate_link(buffer, user);
    track.ready = buffer;
    track.pending = false;
}

static uint64_t checked_frames;
static void checked_link(WAAudioBuffer buffer, void *user)
{
    validate_link(buffer, user);
    checked_frames += waAudioBufferGetLength(buffer);
    waRelease(buffer);
    --checking;
}

/* Called by the audio regression cartridge, discarded from normal builds. */
void check_music(void)
{
    unsigned links = 0;
    for (uint32_t take = 0; take < 20; ++take) {
        open_track(take);
        for (size_t i = 0; i < track.count; ++i) {
            submit_link(i, checked_link);
            ++links;
            if (++checking == 16) drain_checks();
        }
        drain_checks();
        free(track.links);
    }
    printf("music: verified 20 takes, %u links, %llu frames\n", links, (unsigned long long)checked_frames);
}

/* Pump at most one decode per tick. Return true once the next theme can
 * start. Ended tracks leave a short rest, a change of mood fades instead. */
bool music_tick(uint32_t take, bool change)
{
    if (!worklet_started) return false;
    double now = waBaseAudioContextGetCurrentTime(context);
    if (!track.gain) {
        if (change) return true;
        open_track(take);
        track.gain = waBaseAudioContextCreateGain(context);
        waAudioNodeConnect(track.gain, bed, 0, 0);
        track.fade_end = track.next = 0;
    }
    WAAudioParam gain = waGainNodeGetGain(track.gain);
    if (change && !track.fade_end) {
        track.fade_end = now + (track.at ? 2.0 : 0.0);
        waAudioParamCancelAndHoldAtTime(gain, now);
        waAudioParamLinearRampToValueAtTime(gain, 0, track.fade_end);
    }
    /* Until the callback runs it owns a reference into this index. */
    if (track.pending) return false;
    if (track.fade_end ? now >= track.fade_end : (track.at == track.count && now >= track.next + 2.0)) {
        waAudioNodeDisconnect(track.gain);
        waRelease(track.gain);
        track.gain = NULL;
        if (track.ready) waRelease(track.ready);
        track.ready = NULL;
        free(track.links);
        return true;
    }
    /* At most seven links (about 1.3 MiB of decoded stereo) in flight. */
    if (track.at == track.count || track.next > now + 3.0 ||
        (track.fade_end && track.next >= track.fade_end)) return false;

    if (!track.ready) {
        track.pending = true;
        submit_link(track.at, received_link);
        return false;
    }
    WAAudioBuffer buffer = track.ready;
    track.ready = NULL;
    ++track.at;
    WAAudioNode source = waBaseAudioContextCreateBufferSource(context);
    waAudioBufferSourceNodeSetBuffer(source, buffer);
    waAudioNodeConnect(source, track.gain, 0, 0);
    now = waBaseAudioContextGetCurrentTime(context);
    if (track.at == 1) {
        track.next = now + 0.04;
        waAudioParamSetValueAtTime(gain, 0, track.next);
        waAudioParamLinearRampToValueAtTime(gain, 0.24f, track.next + 0.5);
        printf("music: playing %s\n", track.path);
    } else if (track.next < now) {
        printf("music: late link %zu by %.3f s\n", track.at, now - track.next);
        track.next = now + 0.04;
    }
    waAudioScheduledSourceNodeStart(source, track.next);
    track.next += waAudioBufferGetLength(buffer) / 48000.0;
    /* Scheduled nodes live until they finish, even after releasing handles. */
    waRelease(source);
    waRelease(buffer);
    return false;
}
