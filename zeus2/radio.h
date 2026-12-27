/* Included in host.c on the mixer rank. Speech and receiver noise meet
 * at the headset's low-pass filter. Only speech drives the compressor. */
#include <math.h>

static WAAudioNode voices, radio_in, noise_in;
static WAAudioBuffer static_noise;
static double radio_free;

static float radio_random(void)
{
    static uint32_t state = 0x731aca51;
    state ^= state << 13;
    state ^= state >> 17;
    state ^= state << 5;
    return (state >> 8) * 0x1p-24f;
}

static WAAudioNode radio_filter(WABiquadFilterType type, float hz, float q)
{
    WAAudioNode filter = waBaseAudioContextCreateBiquadFilter(context);
    waBiquadFilterNodeSetType(filter, type);
    waAudioParamSetValue(waBiquadFilterNodeGetFrequency(filter), hz);
    waAudioParamSetValue(waBiquadFilterNodeGetQ(filter), q);
    return filter;
}

static void init_radio(void)
{
    voices = waBaseAudioContextCreateGain(context);
    waAudioParamSetValue(waGainNodeGetGain(voices), 0.5f);
    waAudioNodeConnect(voices, waBaseAudioContextGetDestination(context), 0, 0);

    /* Web Audio uses dB for the high/low-pass Q and linear Q for band-pass. */
    radio_in = radio_filter(WABiquadFilterType_Highpass, 300, -3);
    noise_in = radio_filter(WABiquadFilterType_Bandpass, 2200, 1);
    WAAudioNode low = radio_filter(WABiquadFilterType_Lowpass, 3000, -3);
    WAAudioNode compressor = waBaseAudioContextCreateDynamicsCompressor(context);
    waAudioParamSetValue(waDynamicsCompressorNodeGetThreshold(compressor), -20);
    waAudioParamSetValue(waDynamicsCompressorNodeGetKnee(compressor), 8);
    waAudioParamSetValue(waDynamicsCompressorNodeGetRatio(compressor), 4);
    waAudioParamSetValue(waDynamicsCompressorNodeGetAttack(compressor), 0.004f);
    waAudioParamSetValue(waDynamicsCompressorNodeGetRelease(compressor), 0.12f);
    WAAudioNode saturate = waBaseAudioContextCreateWaveShaper(context);
    float curve[257];
    for (int i = 0; i <= 256; i++)
        curve[i] = 0.60f * tanhf(1.45f * (i - 128) / 128);
    waWaveShaperNodeSetCurve(saturate, curve, 257);

    waAudioNodeConnect(radio_in, compressor, 0, 0);
    waAudioNodeConnect(compressor, saturate, 0, 0);
    waAudioNodeConnect(saturate, low, 0, 0);
    waAudioNodeConnect(noise_in, low, 0, 0);
    waAudioNodeConnect(low, voices, 0, 0);
    waRelease(compressor);
    waRelease(saturate);
    waRelease(low);

    /* A different starting point for every call, even on Repeat. */
    if (static_noise) return;
    float noise[48000];
    for (unsigned i = 0; i < 48000; i++) noise[i] = 2 * radio_random() - 1;
    static_noise = waBaseAudioContextCreateBuffer(context, 1, 48000, 48000);
    if (!static_noise) quit(4);
    waAudioBufferCopyToChannel(static_noise, noise, 48000, 0, 0);
}

/* The carrier suppresses static until the sender lets go. Keep it open
 * through the gaps between clips, then close sharply without a digital pop. */
static double receiver_noise(double open, double release, bool quiet)
{
    const double end = release + (quiet ? 0.060 : 0.065 + 0.040 * radio_random());
    const WAAudioNode source = waBaseAudioContextCreateBufferSource(context);
    waAudioBufferSourceNodeSetBuffer(source, static_noise);
    waAudioBufferSourceNodeSetLoop(source, true);
    const WAAudioNode envelope = waBaseAudioContextCreateGain(context);
    const WAAudioParam gain = waGainNodeGetGain(envelope);
    waAudioParamSetValueAtTime(gain, 0, open);
    if (!quiet) {
        /* Short contact click settling into hiss about 30 dB below speech. */
        waAudioParamLinearRampToValueAtTime(gain, 0.12f, open + 0.0005);
        waAudioParamLinearRampToValueAtTime(gain, 0.025f, open + 0.010);
        waAudioParamSetValueAtTime(gain, 0.025f, release);
    }
    waAudioParamLinearRampToValueAtTime(gain, quiet ? 0.10f : 0.28f, release + 0.003);
    waAudioParamLinearRampToValueAtTime(gain, quiet ? 0.07f : 0.22f, end - 0.003);
    waAudioParamLinearRampToValueAtTime(gain, 0, end);
    waAudioNodeConnect(source, envelope, 0, 0);
    waAudioNodeConnect(envelope, noise_in, 0, 0);
    waAudioBufferSourceNodeStartWithOffset(source, open, radio_random());
    waAudioScheduledSourceNodeStop(source, end);
    waRelease(source);
    waRelease(envelope);
    return end;
}

/* Speech off. No clip fetches and no change to the music or engine gain. */
void radio_squelch(void)
{
    double at = fmax(radio_free, waBaseAudioContextGetCurrentTime(context) + 0.04);
    radio_free = receiver_noise(at, at, true);
}
