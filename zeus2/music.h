/* Included in host.c on the mixer rank. Only a few half-second links need
 * to be live at once. All timing follows the Web Audio clock, including
 * suspension by the pause menu. */
#include <math.h>

typedef struct { uint32_t end, frames; } Link;
enum { MUSIC_OVERLAP = 240 }; /* 5 ms of the pre-roll, see soundtrack.py */
static struct {
    char path[32];
    Link *links;
    size_t count, at;
    WAAudioNode gain;
    WAAudioBuffer ready;
    uint32_t advance;
    bool pending;
    double next, fade_end;
} track;

/* One pair of speakers for the mixer. Keep the filters and the delay
 * running across the boundaries between independently decoded links. */
static WAAudioNode music_speakers(void)
{
    static WAAudioNode input;
    if (input) return input;
    input = waBaseAudioContextCreateGain(context);
    waAudioParamSetValue(waGainNodeGetGain(input), 0.85f);

    /* The direct sound is centered. Keep bass out of the delayed copy
     * and give it opposite signs so it cancels on a mono downmix. */
    const WAAudioNode high = waBaseAudioContextCreateBiquadFilter(context);
    waBiquadFilterNodeSetType(high, WABiquadFilterType_Highpass);
    waAudioParamSetValue(waBiquadFilterNodeGetFrequency(high), 250);
    waAudioParamSetValue(waBiquadFilterNodeGetQ(high), -3);
    const WAAudioNode delay = waBaseAudioContextCreateDelay(context, 0.010);
    waAudioParamSetValue(waDelayNodeGetDelayTime(delay), 0.010f);
    waAudioNodeConnect(input, high, 0, 0);
    waAudioNodeConnect(high, delay, 0, 0);

    for (int side = -1; side <= 1; side += 2) {
        const WAAudioNode echo = waBaseAudioContextCreateGain(context);
        waAudioParamSetValue(waGainNodeGetGain(echo), -side * 0.35f);
        waAudioNodeConnect(delay, echo, 0, 0);

        /* One metre away, 30 degrees either side of straight ahead. */
        const WAAudioNode speaker = waBaseAudioContextCreatePanner(context);
        waAudioNodeSetChannelCount(speaker, 1);
        waPannerNodeSetPanningModel(speaker, WAPanningModelType_HRTF);
        waAudioParamSetValue(waPannerNodeGetPositionX(speaker), side * 0.5f);
        waAudioParamSetValue(waPannerNodeGetPositionZ(speaker), -0.8660254f);
        waAudioNodeConnect(input, speaker, 0, 0);
        waAudioNodeConnect(echo, speaker, 0, 0);
        waAudioNodeConnect(speaker, bed, 0, 0);
        waRelease(speaker);
        waRelease(echo);
    }
    waRelease(delay);
    waRelease(high);
    return input;
}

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
    if (!bytes || bytes > 12288) quit(4);
    load_sound(fetchRange(track.path, offset, bytes), bytes, done, link);
}

/* Independent decoders can disagree slightly at a cut. Give the two
 * versions of the same samples complementary gains before scheduling. */
static void fade_edge(WAAudioBuffer buffer, uint32_t offset, bool fade_in)
{
    float edge[MUSIC_OVERLAP];
    waAudioBufferCopyFromChannel(buffer, edge, MUSIC_OVERLAP, 0, offset);
    for (int i = 0; i < MUSIC_OVERLAP; ++i) {
        float t = (float)i / MUSIC_OVERLAP;
        edge[i] *= fade_in ? t : 1 - t;
    }
    waAudioBufferCopyToChannel(buffer, edge, MUSIC_OVERLAP, 0, offset);
}

/* Runs inside the event loop. Return the distance to the next start,
 * or to the end of the recording for the final link. */
static uint32_t prepare_link(WAAudioBuffer buffer, const Link *link)
{
    const bool first = link == track.links, last = link + 1 == track.links + track.count;
    const uint32_t frames = waAudioBufferGetLength(buffer);
    const uint32_t expected = link->frames + (first ? 0 : MUSIC_OVERLAP);
    if (frames != expected || (!last && link->frames < MUSIC_OVERLAP) ||
        waAudioBufferGetNumberOfChannels(buffer) != 1 ||
        waAudioBufferGetSampleRate(buffer) != 48000) {
        fprintf(stderr, "%s link %zu: decoded %u frames, expected %u\n",
                track.path, (size_t)(link - track.links) + 1, frames, expected);
        broken = 4;
        return 0;
    }
    if (!first) fade_edge(buffer, 0, true);
    if (!last) fade_edge(buffer, frames - MUSIC_OVERLAP, false);
    return last ? frames : frames - MUSIC_OVERLAP;
}

static void received_link(WAAudioBuffer buffer, void *user)
{
    track.advance = prepare_link(buffer, user);
    track.ready = buffer;
    track.pending = false;
}

static uint64_t checked_frames;
static void checked_link(WAAudioBuffer buffer, void *user)
{
    checked_frames += prepare_link(buffer, user);
    waRelease(buffer);
    --checking;
}

/* The audio cartridge has no engine mix. A short impulse should reach both
 * ears together, then return with opposite polarity 480 samples later. */
static void check_music_speakers(void)
{
    enum { FRAMES = 8192 };
    WAAudioNode split = waBaseAudioContextCreateChannelSplitter(context, 2), meter[2];
    waAudioNodeConnect(bed, split, 0, 0);
    for (int i = 0; i < 2; ++i) {
        meter[i] = waBaseAudioContextCreateAnalyser(context);
        waAnalyserNodeSetFftSize(meter[i], FRAMES);
        waAudioNodeConnect(split, meter[i], i, 0);
    }
    const float pulse = 0.24f;
    WAAudioBuffer buffer = waBaseAudioContextCreateBuffer(context, 1, 1, 48000);
    waAudioBufferCopyToChannel(buffer, &pulse, 1, 0, 0);
    WAAudioNode source = waBaseAudioContextCreateBufferSource(context);
    waAudioBufferSourceNodeSetBuffer(source, buffer);
    waAudioNodeConnect(source, music_speakers(), 0, 0);
    const double at = waBaseAudioContextGetCurrentTime(context) + 0.04;
    waAudioScheduledSourceNodeStart(source, at);
    waRelease(source);
    waRelease(buffer);

    /* Freeze both histories at the same render quantum. */
    while (waBaseAudioContextGetCurrentTime(context) < at + 0.05) nap(1);
    float samples[2][FRAMES];
    webPromiseRelease(await(waAudioContextSuspend(context)));
    for (int i = 0; i < 2; ++i) {
        waAnalyserNodeGetFloatTimeDomainData(meter[i], samples[i], FRAMES);
        waRelease(meter[i]);
    }
    waAudioNodeDisconnectNode(bed, split);
    waRelease(split);
    webPromiseRelease(await(waAudioContextResume(context)));

    int direct = FRAMES, delayed = FRAMES;
    float center = 0, side = 0, residue = 0;
    for (int i = 0; i < FRAMES; ++i) {
        const float l = samples[0][i], r = samples[1][i];
        if (!(fabsf(l) < 1 && fabsf(r) < 1)) quit(4);
        const float mid = fabsf((l + r) * 0.5f), diff = fabsf((l - r) * 0.5f);
        if (direct == FRAMES && mid > 0.001f) direct = i;
        if (delayed == FRAMES && diff > 0.001f) delayed = i;
        center = fmaxf(center, mid);
        side = fmaxf(side, diff);
        if (i >= direct + 240) residue = fmaxf(residue, mid);
    }
    printf("music: center %.5f, side %.5f, delay %d samples, mono residue %.6f\n",
           center, side, delayed - direct, residue);
    if (delayed - direct != 480 || center < 0.01f || side < 0.01f || residue > 0.0001f) quit(4);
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
    check_music_speakers();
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
        waAudioNodeConnect(track.gain, music_speakers(), 0, 0);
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
    /* At most seven links (about 0.65 MiB of decoded mono) in flight. */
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
    track.next += track.advance / 48000.0;
    /* Scheduled nodes live until they finish, even after releasing handles. */
    waRelease(source);
    waRelease(buffer);
    return false;
}
