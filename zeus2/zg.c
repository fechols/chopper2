/* Chopper 2 on Zeus 2 uses separate texture and sampler bindings.
 * Zeus 2 also measures the GPU and adapts the scene and upscale passes.
 *
 * Chopper 2's frame through webgpu.h (the game's src/frame.rs has the draw
 * list; this draws it): the casters into the sun's atlas, the scene,
 * FXAA over it with the windscreen's drops and the HUD, and that
 * on the player's display. It is the game's zg.c for the console's GPU as it
 * is now, with the same three calls.
 *
 * What WebGPU fixes in a pipeline that the draw list varies (the polygon
 * offset) makes a pipeline for each value met; `--record-pipelines` lists
 * them for the cartridge. A frame's passes are sent at once; its arrays
 * and every draw's block of uniforms are written into buffers before it. */
#include <math.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <web.h>
#include <webgpu/webgpu.h>
#include <webgpu_ext.h>
#include "await.h"

_Noreturn void quit(int code);
enum { SAMPLER_BINDING = 1 };
#ifndef GROUND_ANISOTROPY
#define GROUND_ANISOTROPY 16
#endif

enum { H = CHOPPER_RENDER_HEIGHT, BLOCK_WORDS = 60, BLOCK_BYTES = 4 * BLOCK_WORDS, BLOCK_STEP = 256 };
/* What a lit draw is lit by: words after its block's own (push.glsl's LIT). */
enum { LIT_WORDS = 20 };
static uint32_t scene_width, scene_height;

uint32_t zg_render_height(void) { return H; }

/* The picture's shape: the console's suggestion, as wide as its display
 * from 16:9 through the manifest's 32:9. Preserve vertical field of view,
 * so a wider picture shows more to the sides. The flight CPU and the
 * renderer each read it once at startup and keep it (a rank's memory is
 * its own): the HUD, the scene and the surface never disagree, and a
 * window reshaped later shows the same picture inside bars. */
static void output_size(uint32_t *w, uint32_t *h)
{
    static uint32_t width, height;
    if (!height) {
        const int32_t iw = windowInnerWidth(), ih = windowInnerHeight();
        width = iw > 0 && ih > 0 ? (uint32_t)iw : 1920;
        height = iw > 0 && ih > 0 ? (uint32_t)ih : 1080;
        /* (The console keeps to these limits already.) */
        if (width * 9 < height * 16) width = (height * 16 + 4) / 9;
        if (width * 9 > height * 32) width = height * 32 / 9;
    }
    *w = width;
    *h = height;
}

static uint32_t width_at(uint32_t w, uint32_t h, uint32_t lines)
{
    return (w * lines + h / 2) / h;
}

uint32_t zg_logical_width(void)
{
    uint32_t w, h;
    output_size(&w, &h);
    return width_at(w, h, 540);
}

/* What a frame has room for (frame.rs's arrays). */
/* After a frame's own vertices and indices, those kept from frame to frame
 * (chopper2-render's `Keep`). */
enum { KEPT_VERTICES = 600000, KEPT_INDICES = 1500000 };
/* And the places of meshes drawn at many (chopper2-render's `Place`). */
enum { KEPT_PLACES = 524288, PLACE_BYTES = 32 };
/* A frame's parts (list::Part), after the kept places in the same array: a
 * part is two places long, so the first part is instance PART_BASE. */
enum { PARTS = 32768, PART_BYTES = 64, PART_BASE = KEPT_PLACES * PLACE_BYTES / PART_BYTES };
enum { VERTICES = 350000, INDICES = 1000000, LINE_VERTICES = 6 * 8192, GLASS_VERTICES = 6 * 1024, BLOCKS = 16384 };

typedef struct {
    uint32_t kind, indexed, first, count, base;
    uint32_t places[2];         /* a mesh at many places: the first of them, how many (0: at one) */
    float bias[2];              /* units, slope factor */
    uint32_t state;             /* which of the frame's states it is drawn by */
} zg_draw;

/* What a run of draws is drawn by: its block is staged once. */
typedef struct {
    float depth[2];
    uint32_t block[BLOCK_WORDS + LIT_WORDS];
} zg_state;

typedef struct {
    uint32_t indexed, first, count, base;
    uint32_t places[2];
    uint32_t parts;             /* 1: the places are the frame's parts */
    int32_t viewport[4];
    float bias[2];
    uint32_t clip[16];
} zg_cast;

/* Part of a kept array that the GPU has not yet. */
typedef struct {
    uint32_t stream, first, count;     /* 0 positions, 1 colours, 2 in shadow, 3 indices, 4 places */
} zg_span;

typedef struct {
    /* The arrays, where the GPU before saw them (sues_gpu_addr's). */
    uint32_t pos, col, shade, idx;
    const zg_draw *draws;
    const zg_cast *casts;
    const zg_state *states;
    uint32_t n_draws, n_casts, n_states;
    uint8_t clear[4];
    uint32_t line_pos, line_col, n_line;
    uint32_t line_block[BLOCK_WORDS];
    uint32_t glass, n_glass;
    uint32_t glass_block[BLOCK_WORDS];
    /* How much of the arrays the frame uses. */
    uint32_t n_vert, n_idx;
    uint32_t letters, n_letters;
    uint32_t kept[5];
    const zg_span *spans;
    uint32_t n_spans;
    const float *world;         /* the World block, n_world vec4s (none: no ground) */
    uint32_t n_world;
    uint32_t parts, n_parts;    /* the frame's parts, where the GPU before saw them */
} zg_frame_t;

#define DEPTH WGPUTextureFormat_Depth32Float
#ifndef CHOPPER_FRONT
#define CHOPPER_FRONT WGPUFrontFace_CCW
#endif
#define STR(s) ((WGPUStringView){ s, WGPU_STRLEN })

static WGPUInstance instance;
static WGPUAdapter adapter;
static WGPUDevice device;
static WGPUQueue queue;
static WGPUSurface surface;
/* The scene and post-processing in eight bits a channel (its alpha the cockpit's mark); the shared
 * picture in the display's own format. */
static WGPUTextureFormat scene_format, screen_format;

#define TEXT_VERTICES (4096 * 6)
static WGPUShaderModule text_vs, text_fs;
static WGPURenderPipeline text_pipe;
static WGPUBindGroup font_group;
static WGPUBuffer text_buf;
static WGPUBuffer pos_buf, col_buf, shade_buf, idx_buf, place_buf, line_pos_buf, line_col_buf, glass_buf, block_buf, world_buf;
static WGPUShaderModule ground_vs, ground_fs, ground_flat_fs, own_fs, lit_vs, lit_fs, lit_receiver_fs, placed_vs, placed_cast_vs, part_vs, part_cast_vs;
static uint8_t *stage;                  /* a frame's blocks */
static uint32_t staged;
static WGPUTextureView frame_view, frame_depth_view, atlas_view;
/* The rendering CPU selects the postprocess per picture (frame.rs). */
enum { DIRECT, UPSCALE };
#ifndef CHOPPER_SCALER
#define CHOPPER_SCALER DIRECT
#endif
static uint32_t scaler, output_lines;
static WGPUTexture filtered;
static WGPUBindGroup filtered_group;
static WGPUShaderModule upscale_vs, upscale_fs;
static WGPURenderPipeline upscale_pipe;
static WGPUBindGroupLayout colour_layout;
static WGPUBindGroup smoke_group, block_group, atlas_group, ground_group, frame_linear_group, frame_nearest_group;
static WGPUPipelineLayout cast_layout, scene_layout, ground_layout, post_layout;
static WGPUShaderModule smoke_vs, smoke_fs, cast_vs, flat_vs, flat_fs, receiver_vs, receiver_fs, drop_vs, drop_fs, fxaa_fs, full_vs;
static WGPURenderPipeline line_pipe, drop_pipe, fxaa_pipe;

static void need(bool ok, const char *what)
{
    if (!ok) {
        fprintf(stderr, "chopper2: no %s\n", what);
        quit(1);
    }
}

static void on_adapter(WGPURequestAdapterStatus status, WGPUAdapter a, WGPUStringView message, void *u1, void *u2) { adapter = a; }
static void on_device(WGPURequestDeviceStatus status, WGPUDevice d, WGPUStringView message, void *u1, void *u2) { device = d; }
static void on_pipeline(WGPUCreatePipelineAsyncStatus status, WGPURenderPipeline p, WGPUStringView message, void *to, void *u2)
{
    if (status == WGPUCreatePipelineAsyncStatus_Success) *(WGPURenderPipeline *)to = p;
    else fprintf(stderr, "chopper2: pipeline: %.*s\n", (int)(message.length > 400 ? 400 : message.length), message.data);
}
/* Zeus 2 answers on a later turn. The pipelines are in the cartridge's
 * list, so this returns as soon as the console has looked one up. */
static void answer(WGPUFuture future)
{
    WGPUFutureWaitInfo wait = { .future = future };
    need(future.id && wgpuInstanceWaitAny(instance, 1, &wait, UINT64_MAX) == WGPUWaitStatus_Success, "answer from WebGPU");
}
static void on_error(WGPUDevice const *d, WGPUErrorType type, WGPUStringView message, void *u1, void *u2)
{
    static int said;
    if (said++ < 8) fprintf(stderr, "chopper2: WebGPU: %.*s\n", (int)(message.length > 400 ? 400 : message.length), message.data);
}

static WGPUShaderModule module_of(const char *name)
{
    size_t size;
    void *code = await_bytes(fetchArrayBuffer(name), &size);
    need(code != NULL, name);
    WGPUShaderModuleDescriptor desc = WGPU_SHADER_MODULE_DESCRIPTOR_INIT;
    WGPUShaderSourceSPIRV spirv = WGPU_SHADER_SOURCE_SPIRV_INIT;
    spirv.codeSize = (uint32_t)(size / 4);
    spirv.code = code;
    desc.nextInChain = &spirv.chain;
    WGPUShaderModule m = wgpuDeviceCreateShaderModule(device, &desc);
    free(code);
    need(m != NULL, name);
    return m;
}

static WGPUBuffer buffer_make(uint64_t bytes, WGPUBufferUsage usage)
{
    WGPUBufferDescriptor desc = WGPU_BUFFER_DESCRIPTOR_INIT;
    desc.usage = usage | WGPUBufferUsage_CopyDst;
    desc.size = (bytes + 3) & ~3ull;
    WGPUBuffer b = wgpuDeviceCreateBuffer(device, &desc);
    need(b != NULL, "buffer");
    return b;
}

#include "timing.h"

static WGPUTexture target_texture(uint32_t w, uint32_t h, WGPUTextureFormat format)
{
    WGPUTextureDescriptor desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    desc.usage = WGPUTextureUsage_RenderAttachment | WGPUTextureUsage_TextureBinding;
    desc.size = (WGPUExtent3D){ w, h, 1 };
    desc.format = format;
    WGPUTexture t = wgpuDeviceCreateTexture(device, &desc);
    need(t != NULL, "target");
    return t;
}

static WGPUTextureView target_make(uint32_t w, uint32_t h, WGPUTextureFormat format)
{
    WGPUTexture t = target_texture(w, h, format);
    WGPUTextureView view = wgpuTextureCreateView(t, NULL);
    wgpuTextureRelease(t);
    return view;
}

/* Group 1: a texture (binding 0) and its sampler (SAMPLER_BINDING). */
static WGPUBindGroupLayout texture_layout(bool depth)
{
    WGPUBindGroupLayoutEntry e[2] = { WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT, WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT };
    e[0].binding = 0;
    e[0].visibility = WGPUShaderStage_Fragment;
    /* (A depth texture is read texel by texel, never filtered.) */
    e[0].texture.sampleType = depth ? WGPUTextureSampleType_UnfilterableFloat : WGPUTextureSampleType_Float;
    e[0].texture.viewDimension = WGPUTextureViewDimension_2D;
    e[1].binding = SAMPLER_BINDING;
    e[1].visibility = WGPUShaderStage_Fragment;
    e[1].sampler.type = depth ? WGPUSamplerBindingType_NonFiltering : WGPUSamplerBindingType_Filtering;
    WGPUBindGroupLayoutDescriptor d = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    d.entryCount = 2;
    d.entries = e;
    return wgpuDeviceCreateBindGroupLayout(device, &d);
}

static WGPUBindGroup texture_group(WGPUBindGroupLayout layout, WGPUTextureView view, bool linear)
{
    WGPUSamplerDescriptor sd = WGPU_SAMPLER_DESCRIPTOR_INIT;
    sd.addressModeU = sd.addressModeV = WGPUAddressMode_ClampToEdge;
    sd.magFilter = sd.minFilter = linear ? WGPUFilterMode_Linear : WGPUFilterMode_Nearest;
    WGPUBindGroupEntry e[2] = { WGPU_BIND_GROUP_ENTRY_INIT, WGPU_BIND_GROUP_ENTRY_INIT };
    e[0].binding = 0;
    e[0].textureView = view;
    e[1].binding = SAMPLER_BINDING;
    e[1].sampler = wgpuDeviceCreateSampler(device, &sd);
    WGPUBindGroupDescriptor d = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    d.layout = layout;
    d.entryCount = 2;
    d.entries = e;
    WGPUBindGroup g = wgpuDeviceCreateBindGroup(device, &d);
    wgpuSamplerRelease(e[1].sampler);
    need(g != NULL, "bind group");
    return g;
}

/* The picture's height once the scene is `height` lines, enlarged or not. */
static uint32_t picture_lines(uint32_t height, uint32_t filter)
{
    return filter == DIRECT ? height : height == 540 ? 720 : 1080;
}

/* A surface of another size is made ready off this thread, which a
 * synchronous change holds for some refreshes (25 to 45 ms on a Raspberry
 * Pi 5): just when the game has lowered its detail for a late picture.
 * True once the surface has `lines`. Until then the pictures go on at the
 * size before. A refused request is made again the old way. */
static WebPromise surface_pending;
static bool surface_lines(uint32_t lines, const WGPUSurfaceConfiguration *config)
{
    static uint32_t pending_lines;
#define pending surface_pending
    if (output_lines == lines && !pending) return true;
    /* The first has nothing to draw to meanwhile. */
    if (!output_lines) {
        wgpuSurfaceConfigure(surface, config);
        output_lines = lines;
        return true;
    }
    if (!pending) {
        pending = webSurfaceConfigureAsync(surface, config);
        pending_lines = lines;
        return false;
    }
    const WebPromiseState state = webPromiseGetState(pending);
    if (state == WEB_PENDING) return false;
    webPromiseRelease(pending);
    pending = 0;
    if (state == WEB_FULFILLED) output_lines = pending_lines;
    if (output_lines == lines) return true;
    /* Refused, or the game has since asked for another size. */
    if (state == WEB_FULFILLED) return surface_lines(lines, config);
    wgpuSurfaceConfigure(surface, config);
    output_lines = lines;
    return true;
#undef pending
}

/* Resize only between pictures. The colour and depth targets and the
 * two bindings that sample them change together. The shadow atlas,
 * pipelines, HUD coordinates and display mode stay put. */
static void scene_size(uint32_t height, uint32_t filter)
{
    /* (A request the game has gone back on is still seen to its end:
     * the surface it made must not stay.) */
    const bool same = scene_height == height && scaler == filter;
    if (same && !surface_pending) return;
    WGPUSurfaceConfiguration config = WGPU_SURFACE_CONFIGURATION_INIT;
    config.device = device;
    config.format = screen_format;
    output_size(&config.width, &config.height);
    const uint32_t display_width = config.width, display_height = config.height;
    const uint32_t lines = picture_lines(height, filter);
    config.width = width_at(display_width, display_height, lines);
    config.height = lines;
    /* The targets change with the surface, not before it. */
    if (!surface_lines(lines, &config) || same) return;
    if (filtered_group) wgpuBindGroupRelease(filtered_group);
    if (filtered) wgpuTextureRelease(filtered);
    filtered_group = NULL;
    filtered = NULL;
    if (scene_height) {
        wgpuBindGroupRelease(frame_linear_group);
        wgpuBindGroupRelease(frame_nearest_group);
        wgpuTextureViewRelease(frame_view);
        wgpuTextureViewRelease(frame_depth_view);
    }
    scene_height = height;
    scene_width = width_at(display_width, display_height, height);
    printf("Chopper 2: scene %ux%u, display %ux%u, HUD %ux540\n",
           scene_width, height, display_width, display_height, zg_logical_width());
    scaler = filter;
    if (scaler != DIRECT) {
        filtered = target_texture(scene_width, height, screen_format);
        if (scaler == UPSCALE) {
            WGPUTextureView view = wgpuTextureCreateView(filtered, NULL);
            filtered_group = texture_group(colour_layout, view, true);
            wgpuTextureViewRelease(view);
        }
    }
    printf("After FXAA: %s, picture %ux%u\n", scaler == UPSCALE ? "smoothstep" : "direct", config.width, lines);
    frame_view = target_make(scene_width, height, scene_format);
    frame_depth_view = target_make(scene_width, height, DEPTH);
    frame_linear_group = texture_group(colour_layout, frame_view, true);
    frame_nearest_group = texture_group(colour_layout, frame_view, false);
}

/* Imported once by the graphics CPU. The texture is already premultiplied
 * in linear light, and the hardware decodes its sRGB storage on sampling. */
static WGPUBindGroup smoke_make(WGPUBindGroupLayout layout)
{
    size_t len;
    void *bytes = await_bytes(fetchArrayBuffer("smoke.rgba"), &len);
    enum { SIDE = 128, ROWS = SIDE * 10 };
    need(bytes && len == SIDE * ROWS * 4, "smoke.rgba");
    WGPUTextureDescriptor desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    desc.usage = WGPUTextureUsage_CopyDst | WGPUTextureUsage_TextureBinding;
    desc.format = WGPUTextureFormat_RGBA8UnormSrgb;
    desc.size = (WGPUExtent3D){ SIDE, ROWS, 1 };
    WGPUTexture tex = wgpuDeviceCreateTexture(device, &desc);
    need(tex != NULL, "smoke texture");
    WGPUTexelCopyTextureInfo dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    dst.texture = tex;
    WGPUTexelCopyBufferLayout rows = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    rows.bytesPerRow = SIDE * 4;
    rows.rowsPerImage = ROWS;
    wgpuQueueWriteTexture(queue, &dst, bytes, len, &rows, &desc.size);
    free(bytes);
    WGPUTextureView view = wgpuTextureCreateView(tex, NULL);
    WGPUBindGroup group = texture_group(layout, view, true);
    wgpuTextureViewRelease(view);
    wgpuTextureRelease(tex);
    return group;
}

/* The ground's texture and the meshes' (texture.glsl; assets/ground/bake.py
 * and assets/surface/bake.py make the files): a tile for each class of ground
 * and then one for each material, a layer each, with every mip, repeated.
 * The tiles are opaque. Use the manifest's rgba targets for the extra
 * detail of BC7 and ASTC over BC1 and ETC2 RGB. */
enum { GROUND_SIDE = 256, GROUND_TILES = 12, SURFACE_TILES = 15, GROUND_LAYERS = GROUND_TILES + SURFACE_TILES, GROUND_MIPS = 9 };
static WGPUBindGroupLayout ground_texture_layout(void)
{
    WGPUBindGroupLayoutEntry e[3] = { WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT, WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT, WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT };
    e[0].binding = 0;
    e[0].visibility = WGPUShaderStage_Fragment;
    e[0].texture.sampleType = WGPUTextureSampleType_Float;
    e[0].texture.viewDimension = WGPUTextureViewDimension_2DArray;
    /* The ground's sampler, and the meshes' (which does not stretch a read). */
    for (uint32_t k = 1; k < 3; k++) {
        e[k].binding = k;
        e[k].visibility = WGPUShaderStage_Fragment;
        e[k].sampler.type = WGPUSamplerBindingType_Filtering;
    }
    WGPUBindGroupLayoutDescriptor d = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    d.entryCount = 3;
    d.entries = e;
    return wgpuDeviceCreateBindGroupLayout(device, &d);
}

static WGPUTextureFormat tile_format(const char *file, uint32_t layers)
{
    char url[64];
    snprintf(url, sizeof url, "%s?info", file);
    size_t len;
    TextureInfo *info = await_bytes(fetchArrayBuffer(url), &len);
    need(info && len == sizeof *info && info->width == GROUND_SIDE && info->height == GROUND_SIDE &&
         info->layers == layers && info->faces == 1 && info->mipLevelCount == GROUND_MIPS, url);
    WGPUTextureFormat format = (WGPUTextureFormat)info->format;
    free(info);
    return format;
}

static WGPUTexture tile_array(void)
{
    const double start = performanceNow();
    const WGPUTextureFormat format = tile_format("ground.ktx2", GROUND_TILES);
    need(tile_format("surface.ktx2", SURFACE_TILES) == format, "matching tile formats");
    const char *name;
    switch (format) {
    case WGPUTextureFormat_BC7RGBAUnorm: name = "BC7"; break;
    case WGPUTextureFormat_ASTC4x4Unorm: name = "ASTC 4x4"; break;
    case WGPUTextureFormat_ETC2RGBA8Unorm: name = "ETC2 RGBA8"; break;
    case WGPUTextureFormat_RGBA8Unorm: name = "RGBA8"; break;
    default: fprintf(stderr, "chopper2: unexpected tile format %#x\n", format); quit(1);
    }
    /* Each compressed format uses 16 bytes per 4x4 block, even at 2x2 and 1x1. */
    const uint32_t block = format == WGPUTextureFormat_RGBA8Unorm ? 1 : 4;
    const uint32_t stride = block == 1 ? 4 : 16;
    WGPUTextureDescriptor desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    desc.usage = WGPUTextureUsage_CopyDst | WGPUTextureUsage_TextureBinding;
    desc.format = format;
    desc.size = (WGPUExtent3D){ GROUND_SIDE, GROUND_SIDE, GROUND_LAYERS };
    desc.mipLevelCount = GROUND_MIPS;
    WGPUTexture tex = wgpuDeviceCreateTexture(device, &desc);
    need(tex != NULL, "ground texture");
    uint32_t bytes = 0;
    for (uint32_t m = 0; m < GROUND_MIPS; m++) {
        /* Fetch one mip at a time. Zeus transcodes each image directly into
         * a native buffer we can pass on to the queue without a Wasm copy. */
        WebPromise pending[GROUND_LAYERS];
        for (uint32_t i = 0; i < GROUND_LAYERS; i++) {
            char url[64];
            const bool ground = i < GROUND_TILES;
            snprintf(url, sizeof url, "%s?level=%u&layer=%u", ground ? "ground.ktx2" : "surface.ktx2",
                     m, ground ? i : i - GROUND_TILES);
            pending[i] = fetchArrayBuffer(url);
        }
        const uint32_t across = ((GROUND_SIDE >> m) + block - 1) / block;
        const WGPUExtent3D size = { across * block, across * block, 1 };
        WGPUTexelCopyBufferLayout rows = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
        rows.bytesPerRow = across * stride;
        rows.rowsPerImage = across;
        WGPUTexelCopyTextureInfo dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
        dst.texture = tex;
        dst.mipLevel = m;
        for (uint32_t i = 0; i < GROUND_LAYERS; i++) {
            WebBuffer image = await_buffer(pending[i]);
            need(image && webBufferSize(image) == rows.bytesPerRow * across, "transcoded tile");
            dst.origin.z = i;
            pending[i] = webQueueWriteTextureAsync(queue, &dst, image, &rows, &size);
            webBufferRelease(image);
        }
        for (uint32_t i = 0; i < GROUND_LAYERS; i++) {
            need(webPromiseGetState(await(pending[i])) == WEB_FULFILLED, "tile upload");
            webPromiseRelease(pending[i]);
        }
        bytes += rows.bytesPerRow * across * GROUND_LAYERS;
    }
    printf("Chopper 2: tiles %s, %u bytes, loaded in %u ms\n", name, bytes, (uint32_t)(performanceNow() - start));
    return tex;
}

static WGPUBindGroup ground_make(WGPUBindGroupLayout layout)
{
    WGPUTexture tex = tile_array();
    WGPUTextureViewDescriptor vd = WGPU_TEXTURE_VIEW_DESCRIPTOR_INIT;
    vd.dimension = WGPUTextureViewDimension_2DArray;
    WGPUTextureView view = wgpuTextureCreateView(tex, &vd);
    WGPUSamplerDescriptor sd = WGPU_SAMPLER_DESCRIPTOR_INIT;
    sd.addressModeU = sd.addressModeV = WGPUAddressMode_Repeat;
    sd.magFilter = sd.minFilter = WGPUFilterMode_Linear;
    sd.mipmapFilter = WGPUMipmapFilterMode_Linear;
    /* (Seen from a helicopter the ground is nearly edge on: texture.glsl's
     * STRETCH is this.) */
    sd.maxAnisotropy = GROUND_ANISOTROPY;
    WGPUBindGroupEntry e[3] = { WGPU_BIND_GROUP_ENTRY_INIT, WGPU_BIND_GROUP_ENTRY_INIT, WGPU_BIND_GROUP_ENTRY_INIT };
    e[0].binding = 0;
    e[0].textureView = view;
    e[1].binding = SAMPLER_BINDING;
    e[1].sampler = wgpuDeviceCreateSampler(device, &sd);
    /* (The meshes' reads are not stretched.) */
    sd.maxAnisotropy = 1;
    e[2].binding = 2;
    e[2].sampler = wgpuDeviceCreateSampler(device, &sd);
    WGPUBindGroupDescriptor d = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    d.layout = layout;
    d.entryCount = 3;
    d.entries = e;
    WGPUBindGroup group = wgpuDeviceCreateBindGroup(device, &d);
    need(group != NULL, "ground bind group");
    wgpuSamplerRelease(e[1].sampler);
    wgpuSamplerRelease(e[2].sampler);
    wgpuTextureViewRelease(view);
    wgpuTextureRelease(tex);
    return group;
}

/* Upload the shared R8 glyph mask once, independent of the selected language. */
static WGPUBindGroup font_make(WGPUBindGroupLayout layout, const uint8_t *mask, uint32_t w, uint32_t h)
{
    WGPUTextureDescriptor desc = WGPU_TEXTURE_DESCRIPTOR_INIT;
    desc.usage = WGPUTextureUsage_CopyDst | WGPUTextureUsage_TextureBinding;
    desc.format = WGPUTextureFormat_R8Unorm;
    desc.size = (WGPUExtent3D){ w, h, 1 };
    WGPUTexture tex = wgpuDeviceCreateTexture(device, &desc);
    need(tex != NULL, "letter mask");
    WGPUTexelCopyTextureInfo dst = WGPU_TEXEL_COPY_TEXTURE_INFO_INIT;
    dst.texture = tex;
    WGPUTexelCopyBufferLayout rows = WGPU_TEXEL_COPY_BUFFER_LAYOUT_INIT;
    rows.bytesPerRow = w;
    rows.rowsPerImage = h;
    wgpuQueueWriteTexture(queue, &dst, mask, w * h, &rows, &desc.size);
    WGPUTextureView view = wgpuTextureCreateView(tex, NULL);
    WGPUBindGroup group = texture_group(layout, view, true);
    wgpuTextureViewRelease(view);
    wgpuTextureRelease(tex);
    return group;
}

/* ---- Pipelines ---- */

/* Scene draw IDs are shared with src/frame.rs. */
enum { K_FLAT, K_RECEIVER, K_OVERLAY, K_DECAL, K_CAST, K_LINE, K_TEXT, K_DROP, K_FXAA, K_SMOKE = 9, K_UPSCALE,
       K_GROUND, K_GROUND_FLAT, K_GROUND_OWN, K_LIT, K_LIT_RECEIVER, K_LIT_PLACED, K_LIT_DECAL, K_CAST_PLACED, K_LIT_PART, K_CAST_PART,
       /* The four lit kinds again, near enough for their materials' texture (surface.glsl). */
       K_LIT_FINE, K_LIT_RECEIVER_FINE, K_LIT_PLACED_FINE, K_LIT_PART_FINE };
/* The light the ground is lit by (world.glsl's World block), in vec4s. */
enum { WORLD_WORDS = 4 * (5 + 3 * 15 + 1 + 11) };

/* The kinds that read the tiles (group 2): the ground's and the near lit meshes'. */
static bool textured(int kind)
{
    return kind == K_GROUND || kind == K_GROUND_FLAT || kind == K_GROUND_OWN || kind == K_LIT_FINE || kind == K_LIT_RECEIVER_FINE || kind == K_LIT_PLACED_FINE || kind == K_LIT_PART_FINE;
}

static WGPUVertexAttribute attribute(WGPUVertexFormat format, uint32_t offset, uint32_t location)
{
    WGPUVertexAttribute a = WGPU_VERTEX_ATTRIBUTE_INIT;
    a.format = format;
    a.offset = offset;
    a.shaderLocation = location;
    return a;
}

static WGPURenderPipeline pipeline_make(int kind, int32_t units, float slope)
{
    /* The draw list's arrays as they are: positions in buffer 0, colours in
     * 1, shadowed colours in 2. A drop's corner is six floats in one. */
    WGPUVertexAttribute a[8];
    WGPUVertexBufferLayout b[4] = { WGPU_VERTEX_BUFFER_LAYOUT_INIT, WGPU_VERTEX_BUFFER_LAYOUT_INIT, WGPU_VERTEX_BUFFER_LAYOUT_INIT, WGPU_VERTEX_BUFFER_LAYOUT_INIT };
    size_t nb = 0;
    bool placed = kind == K_LIT_PLACED || kind == K_LIT_PLACED_FINE || kind == K_CAST_PLACED;
    bool parts = kind == K_LIT_PART || kind == K_LIT_PART_FINE || kind == K_CAST_PART;
    WGPUShaderModule vs = flat_vs, fs = flat_fs;
    bool depth = false, write = false, cull = false, scene = true;
    switch (kind) {
    case K_CAST: vs = cast_vs, fs = NULL, nb = 1, depth = write = true; break;
    case K_CAST_PLACED: vs = placed_cast_vs, fs = NULL, nb = 1, depth = write = true; break;
    case K_LIT_PLACED_FINE: vs = placed_vs, fs = lit_fs, nb = 3, depth = write = cull = true; break;
    case K_LIT_PLACED: vs = placed_vs, nb = 3, depth = write = cull = true; break;
    case K_CAST_PART: vs = part_cast_vs, fs = NULL, nb = 1, depth = write = true; break;
    case K_LIT_PART_FINE: vs = part_vs, fs = lit_fs, nb = 3, depth = write = cull = true; break;
    case K_LIT_PART: vs = part_vs, nb = 3, depth = write = cull = true; break;
    case K_FLAT: nb = 2, depth = write = cull = true; break;
    case K_RECEIVER: vs = receiver_vs, fs = receiver_fs, nb = 3, depth = write = cull = true; break;
    case K_OVERLAY: vs = receiver_vs, fs = receiver_fs, nb = 3, depth = cull = true; break;
    /* The ground, lit here: its third array is not a colour. */
    case K_GROUND: vs = ground_vs, fs = ground_fs, nb = 3, depth = write = cull = true; break;
    case K_GROUND_FLAT: vs = ground_vs, fs = ground_flat_fs, nb = 3, depth = write = cull = true; break;
    case K_GROUND_OWN: vs = ground_vs, fs = own_fs, nb = 3, depth = cull = true; break;
    /* Meshes lit here: their second and third arrays are what to light. */
    case K_LIT_FINE: vs = lit_vs, fs = lit_fs, nb = 3, depth = write = cull = true; break;
    case K_LIT: vs = lit_vs, nb = 3, depth = write = cull = true; break;
    case K_LIT_RECEIVER_FINE: vs = lit_vs, fs = lit_receiver_fs, nb = 3, depth = write = cull = true; break;
    case K_LIT_RECEIVER: vs = lit_vs, fs = receiver_fs, nb = 3, depth = write = cull = true; break;
    case K_DECAL: nb = 2, depth = true; break;
    case K_LIT_DECAL: vs = lit_vs, nb = 3, depth = true; break;
    case K_TEXT: vs = text_vs, fs = text_fs, scene = false; break;
    case K_LINE: nb = 2, scene = false; break;
    case K_SMOKE: vs = smoke_vs, fs = smoke_fs, nb = 3, depth = true, scene = false; break;
    case K_DROP: vs = drop_vs, fs = drop_fs, scene = false; break;
    case K_FXAA: vs = full_vs, fs = fxaa_fs, scene = false; break;
    case K_UPSCALE: vs = upscale_vs, fs = upscale_fs, scene = false; break;
    default: need(false, "known pipeline"); break;
    }
    if (kind == K_TEXT) {
        a[0] = attribute(WGPUVertexFormat_Float32x3, 0, 0);
        a[1] = attribute(WGPUVertexFormat_Float32x2, 12, 1);
        a[2] = attribute(WGPUVertexFormat_Unorm8x4, 20, 2);
        b[0].arrayStride = 24;
        b[0].attributeCount = 3;
        b[0].attributes = a;
        nb = 1;
    } else if (kind == K_DROP) {
        a[0] = attribute(WGPUVertexFormat_Float32x4, 0, 0);
        a[1] = attribute(WGPUVertexFormat_Float32x2, 16, 1);
        b[0].arrayStride = 24;
        b[0].attributeCount = 2;
        b[0].attributes = a;
        nb = 1;
    } else {
        static const WGPUVertexFormat formats[3] = { WGPUVertexFormat_Float32x3, WGPUVertexFormat_Unorm8x4, WGPUVertexFormat_Unorm8x4 };
        for (size_t i = 0; i < nb; i++) {
            a[i] = attribute(formats[i], 0, (uint32_t)i);
            b[i].arrayStride = i ? 4 : 12;
            b[i].attributeCount = 1;
            b[i].attributes = &a[i];
        }
        if (placed) {
            /* After the mesh's arrays, its places: one for each instance. */
            a[3] = attribute(WGPUVertexFormat_Float32x3, 0, 3);
            a[4] = attribute(WGPUVertexFormat_Float32x4, 12, 4);
            a[5] = attribute(WGPUVertexFormat_Unorm8x4, 28, 5);
            b[nb].arrayStride = PLACE_BYTES;
            b[nb].stepMode = WGPUVertexStepMode_Instance;
            b[nb].attributeCount = 3;
            b[nb].attributes = &a[3];
            nb++;
        }
        if (parts) {
            /* A part for each instance: its matrix's rows, its colour, its numbers. A caster reads
             * the matrix and the numbers only. */
            a[3] = attribute(WGPUVertexFormat_Float32x4, 0, 3);
            a[4] = attribute(WGPUVertexFormat_Float32x4, 16, 4);
            a[5] = attribute(WGPUVertexFormat_Float32x4, 32, 5);
            a[6] = attribute(WGPUVertexFormat_Float32x3, 52, 7);
            a[7] = attribute(WGPUVertexFormat_Unorm8x4, 48, 6);
            b[nb].arrayStride = PART_BYTES;
            b[nb].stepMode = WGPUVertexStepMode_Instance;
            b[nb].attributeCount = kind == K_CAST_PART ? 4 : 5;
            b[nb].attributes = &a[3];
            nb++;
        }
    }

    WGPUColorTargetState target = WGPU_COLOR_TARGET_STATE_INIT;
    target.format = scene || kind == K_SMOKE ? scene_format : screen_format;
    /* Alpha in the scene is a mask used by the windscreen. Keep that
     * channel out of the finished picture, including RGBA screenshots. */
    if (!scene && kind != K_SMOKE)
        target.writeMask = WGPUColorWriteMask_Red | WGPUColorWriteMask_Green | WGPUColorWriteMask_Blue;
    WGPUBlendState over = WGPU_BLEND_STATE_INIT;
    if (kind == K_SMOKE || kind == K_TEXT) {
        over.color.operation = WGPUBlendOperation_Add;
        over.color.srcFactor = WGPUBlendFactor_One;
        over.color.dstFactor = WGPUBlendFactor_OneMinusSrcAlpha;
        over.alpha = over.color;
        target.blend = &over;
    }
    WGPUFragmentState fragment = WGPU_FRAGMENT_STATE_INIT;
    fragment.module = fs;
    fragment.entryPoint = STR("main");
    fragment.targetCount = 1;
    fragment.targets = &target;
    WGPUDepthStencilState ds = WGPU_DEPTH_STENCIL_STATE_INIT;
    ds.format = DEPTH;
    ds.depthWriteEnabled = write ? WGPUOptionalBool_True : WGPUOptionalBool_False;
    ds.depthCompare = write ? WGPUCompareFunction_Less : WGPUCompareFunction_LessEqual;
    ds.depthBias = units;
    ds.depthBiasSlopeScale = slope;

    WGPURenderPipelineDescriptor desc = WGPU_RENDER_PIPELINE_DESCRIPTOR_INIT;
    const bool ground = textured(kind);
    desc.layout = kind == K_CAST || kind == K_CAST_PLACED || kind == K_CAST_PART ? cast_layout : ground ? ground_layout : scene ? scene_layout : post_layout;
    desc.vertex.module = vs;
    desc.vertex.entryPoint = STR("main");
    desc.vertex.bufferCount = nb;
    desc.vertex.buffers = b;
    if (fs) desc.fragment = &fragment;
    if (depth) desc.depthStencil = &ds;
    /* The meshes are wound anticlockwise from outside, and clip space here
     * is OpenGL's way up (zg_frame turns each block's y over). */
    desc.primitive.frontFace = CHOPPER_FRONT;
    desc.primitive.cullMode = cull ? WGPUCullMode_Back : WGPUCullMode_None;
    WGPURenderPipeline p = NULL;
    WGPUCreateRenderPipelineAsyncCallbackInfo made = WGPU_CREATE_RENDER_PIPELINE_ASYNC_CALLBACK_INFO_INIT;
    made.mode = WGPUCallbackMode_WaitAnyOnly;
    made.callback = on_pipeline;
    made.userdata1 = &p;
    answer(wgpuDeviceCreateRenderPipelineAsync(device, &desc, made));
    need(p != NULL, "pipeline");
    return p;
}

/* The scene's and the casters' pipelines, by what the draw list varies. */
static struct {
    int kind;
    int32_t units;
    float slope;
    WGPURenderPipeline pipeline;
} pipes[64];
static int n_pipes;

static WGPURenderPipeline pipeline_of(int kind, const float bias[2])
{
    int32_t units = (int32_t)lroundf(bias[0]);
    for (int i = 0; i < n_pipes; i++)
        if (pipes[i].kind == kind && pipes[i].units == units && pipes[i].slope == bias[1]) return pipes[i].pipeline;
    need(n_pipes < 64, "room for another pipeline");
    pipes[n_pipes].kind = kind, pipes[n_pipes].units = units, pipes[n_pipes].slope = bias[1];
    return pipes[n_pipes++].pipeline = pipeline_make(kind, units, bias[1]);
}

void zg_init(uint32_t atlas_size, const uint8_t *mask, uint32_t width, uint32_t height)
{
    instance = wgpuCreateInstance(NULL);
    WGPURequestAdapterCallbackInfo adapter_info = WGPU_REQUEST_ADAPTER_CALLBACK_INFO_INIT;
    adapter_info.mode = WGPUCallbackMode_WaitAnyOnly;
    adapter_info.callback = on_adapter;
    answer(wgpuInstanceRequestAdapter(instance, NULL, adapter_info));
    need(adapter != NULL, "WebGPU adapter");
    WGPUDeviceDescriptor device_desc = WGPU_DEVICE_DESCRIPTOR_INIT;
    const WGPUFeatureName optional[] = {
        WGPUFeatureName_TimestampQuery, WGPUFeatureName_TextureCompressionBC,
        WGPUFeatureName_TextureCompressionASTC, WGPUFeatureName_TextureCompressionETC2
    };
    enum { N_FEATURES = sizeof optional / sizeof optional[0] };
    WGPUFeatureName features[N_FEATURES];
    for (size_t i = 0; i < N_FEATURES; i++)
        if (wgpuAdapterHasFeature(adapter, optional[i])) features[device_desc.requiredFeatureCount++] = optional[i];
    device_desc.requiredFeatures = features;
    device_desc.uncapturedErrorCallbackInfo.callback = on_error;
    WGPURequestDeviceCallbackInfo device_info = WGPU_REQUEST_DEVICE_CALLBACK_INFO_INIT;
    device_info.mode = WGPUCallbackMode_WaitAnyOnly;
    device_info.callback = on_device;
    answer(wgpuAdapterRequestDevice(adapter, &device_desc, device_info));
    need(device != NULL, "WebGPU device");
    queue = wgpuDeviceGetQueue(device);
    timer_init();

    /* Keep the display mode independent of the scene's resolution. */
    WGPUSurfaceDescriptor surface_desc = WGPU_SURFACE_DESCRIPTOR_INIT;
    surface = wgpuInstanceCreateSurface(instance, &surface_desc);
    scene_format = WGPUTextureFormat_RGBA8Unorm;
    screen_format = WGPUTextureFormat_RGBA8Unorm;
    printf("Chopper 2: RGBA8 colour, Depth32Float Z\n");

    pos_buf = buffer_make((VERTICES + KEPT_VERTICES) * 12, WGPUBufferUsage_Vertex);
    col_buf = buffer_make((VERTICES + KEPT_VERTICES) * 4, WGPUBufferUsage_Vertex);
    shade_buf = buffer_make((VERTICES + KEPT_VERTICES) * 4, WGPUBufferUsage_Vertex);
    idx_buf = buffer_make((INDICES + KEPT_INDICES) * 2, WGPUBufferUsage_Index);
    place_buf = buffer_make(KEPT_PLACES * PLACE_BYTES + PARTS * PART_BYTES, WGPUBufferUsage_Vertex);
    line_pos_buf = buffer_make(LINE_VERTICES * 12, WGPUBufferUsage_Vertex);
    line_col_buf = buffer_make(LINE_VERTICES * 4, WGPUBufferUsage_Vertex);
    text_buf = buffer_make(TEXT_VERTICES * 24, WGPUBufferUsage_Vertex);
    glass_buf = buffer_make(GLASS_VERTICES * 24, WGPUBufferUsage_Vertex);
    block_buf = buffer_make(BLOCKS * BLOCK_STEP, WGPUBufferUsage_Uniform);
    world_buf = buffer_make(4 * WORLD_WORDS, WGPUBufferUsage_Uniform);
    stage = malloc(BLOCKS * BLOCK_STEP);
    need(stage != NULL, "room for a frame's blocks");

    /* (The atlas is half as high as it is wide, and depth alone.) */
    atlas_view = target_make(atlas_size, atlas_size / 2, DEPTH);

    /* Group 0: a draw's block, at the offset the draw gives, and the
     * frame's light for what the GPU lights (the same for every draw). */
    WGPUBindGroupLayoutEntry block[2] = { WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT, WGPU_BIND_GROUP_LAYOUT_ENTRY_INIT };
    block[0].binding = 0;
    block[0].visibility = WGPUShaderStage_Vertex | WGPUShaderStage_Fragment;
    block[0].buffer.type = WGPUBufferBindingType_Uniform;
    block[0].buffer.hasDynamicOffset = true;
    block[1].binding = 1;
    block[1].visibility = WGPUShaderStage_Vertex;
    block[1].buffer.type = WGPUBufferBindingType_Uniform;
    WGPUBindGroupLayoutDescriptor layout_desc = WGPU_BIND_GROUP_LAYOUT_DESCRIPTOR_INIT;
    layout_desc.entryCount = 2;
    layout_desc.entries = block;
    WGPUBindGroupLayout block_layout = wgpuDeviceCreateBindGroupLayout(device, &layout_desc);
    WGPUBindGroupEntry e[2] = { WGPU_BIND_GROUP_ENTRY_INIT, WGPU_BIND_GROUP_ENTRY_INIT };
    e[0].binding = 0;
    e[0].buffer = block_buf;
    e[0].size = BLOCK_BYTES + 4 * LIT_WORDS;
    e[1].binding = 1;
    e[1].buffer = world_buf;
    e[1].size = 4 * WORLD_WORDS;
    WGPUBindGroupDescriptor group_desc = WGPU_BIND_GROUP_DESCRIPTOR_INIT;
    group_desc.layout = block_layout;
    group_desc.entryCount = 2;
    group_desc.entries = e;
    block_group = wgpuDeviceCreateBindGroup(device, &group_desc);

    /* Group 1: the atlas for the scene, a frame for what is drawn over one. */
    WGPUBindGroupLayout depth_layout = texture_layout(true);
    colour_layout = texture_layout(false);
    WGPUBindGroupLayout both[2] = { block_layout, depth_layout };
    WGPUPipelineLayoutDescriptor pl = WGPU_PIPELINE_LAYOUT_DESCRIPTOR_INIT;
    pl.bindGroupLayoutCount = 2;
    pl.bindGroupLayouts = both;
    scene_layout = wgpuDeviceCreatePipelineLayout(device, &pl);
    /* (The ground's has its texture after the atlas.) */
    WGPUBindGroupLayout tiles_layout = ground_texture_layout();
    WGPUBindGroupLayout three[3] = { block_layout, depth_layout, tiles_layout };
    pl.bindGroupLayoutCount = 3;
    pl.bindGroupLayouts = three;
    ground_layout = wgpuDeviceCreatePipelineLayout(device, &pl);
    pl.bindGroupLayoutCount = 2;
    pl.bindGroupLayouts = both;
    both[1] = colour_layout;
    post_layout = wgpuDeviceCreatePipelineLayout(device, &pl);
    /* (The casters are drawn into the atlas: they have the block alone.) */
    pl.bindGroupLayoutCount = 1;
    cast_layout = wgpuDeviceCreatePipelineLayout(device, &pl);
    atlas_group = texture_group(depth_layout, atlas_view, false);
    font_group = font_make(colour_layout, mask, width, height);
    smoke_group = smoke_make(colour_layout);
    ground_group = ground_make(tiles_layout);

    cast_vs = module_of("cast.vert.spv");
    flat_vs = module_of("flat.vert.spv"), flat_fs = module_of("flat.frag.spv");
    receiver_vs = module_of("receiver.vert.spv"), receiver_fs = module_of("receiver.frag.spv");
    ground_vs = module_of("ground.vert.spv"), own_fs = module_of("own.frag.spv");
    ground_fs = module_of("ground.frag.spv"), ground_flat_fs = module_of("ground_flat.frag.spv");
    lit_fs = module_of("lit.frag.spv"), lit_receiver_fs = module_of("lit_receiver.frag.spv");
    lit_vs = module_of("lit.vert.spv");
    placed_vs = module_of("placed.vert.spv"), placed_cast_vs = module_of("placed_cast.vert.spv");
    part_vs = module_of("part.vert.spv"), part_cast_vs = module_of("part_cast.vert.spv");
    drop_vs = module_of("drop.vert.spv"), drop_fs = module_of("drop.frag.spv");
    fxaa_fs = module_of("fxaa.frag.spv");

    full_vs = module_of("full.vert.spv");
    upscale_vs = module_of("upscale.vert.spv"), upscale_fs = module_of("upscale.frag.spv");
    smoke_vs = module_of("smoke.vert.spv"), smoke_fs = module_of("smoke.frag.spv");
    text_vs = module_of("letters.vert.spv"), text_fs = module_of("letters.frag.spv");
    text_pipe = pipeline_make(K_TEXT, 0, 0.0f);
    line_pipe = pipeline_make(K_LINE, 0, 0.0f);
    drop_pipe = pipeline_make(K_DROP, 0, 0.0f);
    fxaa_pipe = pipeline_make(K_FXAA, 0, 0.0f);
    upscale_pipe = pipeline_make(K_UPSCALE, 0, 0.0f);
    /* Record even the effects absent on the first clear day. The two
     * shadow biases are the island's and cockpit's, in frame.rs units. */
    const float plain[2] = {0}, overlay[2] = {-512, -1};
    pipeline_of(K_FLAT, plain);
    pipeline_of(K_RECEIVER, plain);
    pipeline_of(K_OVERLAY, overlay);
    pipeline_of(K_GROUND, plain);
    pipeline_of(K_GROUND_FLAT, plain);
    pipeline_of(K_GROUND_OWN, overlay);
    pipeline_of(K_LIT, plain);
    pipeline_of(K_LIT_RECEIVER, plain);
    pipeline_of(K_LIT_PLACED, plain);
    pipeline_of(K_LIT_PART, plain);
    pipeline_of(K_LIT_FINE, plain);
    pipeline_of(K_LIT_RECEIVER_FINE, plain);
    pipeline_of(K_LIT_PLACED_FINE, plain);
    pipeline_of(K_LIT_PART_FINE, plain);
    pipeline_of(K_DECAL, overlay);
    pipeline_of(K_LIT_DECAL, overlay);
    pipeline_of(K_SMOKE, plain);
    pipeline_of(K_CAST, (float[2]){512, 1.5f});
    pipeline_of(K_CAST, (float[2]){1024, 2});
    pipeline_of(K_CAST_PLACED, (float[2]){512, 1.5f});
    pipeline_of(K_CAST_PLACED, (float[2]){1024, 2});
    pipeline_of(K_CAST_PART, (float[2]){512, 1.5f});
    pipeline_of(K_CAST_PART, (float[2]){1024, 2});
}

/* The RAM at one of the frame's addresses. */
static const void *ram(uint32_t gpu_addr)
{
    return (const void *)(uintptr_t)gpu_addr;
}

static void put(WGPUBuffer to, uint32_t gpu_addr, uint64_t bytes)
{
    if (bytes) wgpuQueueWriteBuffer(queue, to, 0, ram(gpu_addr), (bytes + 3) & ~3ull);
}

/* A block among the frame's, where a draw finds it: `words` of it given, the
 * rest zeros. The game's clip space has y down (the GPU before's, Vulkan's);
 * WebGPU's has y up. */
static const uint32_t *last;            /* the block block_put staged last, this frame */

static uint32_t block_put(const uint32_t *block, unsigned words)
{
    /* The block before, where this is the same: a run of draws (the terrain's
     * nodes) has one between them. */
    static unsigned last_words;
    static uint32_t last_at;
    if (last && last_words == words && !memcmp(last, block, 4 * words)) return last_at;
    /* (A lit draw's block is longer than a step: it takes two. Every
     * block is bound as long as the longest, so one step stays free.) */
    uint32_t bytes = 4 * words > BLOCK_STEP ? 2 * BLOCK_STEP : BLOCK_STEP;
    last = NULL;
    if (staged + bytes + BLOCK_STEP > BLOCKS * BLOCK_STEP) return 0;
    last = block, last_words = words;
    float *to = (float *)(stage + staged);
    memcpy(to, block, 4 * words);
    memset((uint8_t *)to + 4 * words, 0, bytes - 4 * words);
#ifdef CHOPPER_Y_UP
    to[1] = -to[1], to[5] = -to[5], to[9] = -to[9], to[13] = -to[13];
#endif
    last_at = staged;
    staged += bytes;
    return last_at;
}

static void draw(WGPURenderPassEncoder pass, uint32_t indexed, uint32_t first, uint32_t count, uint32_t base, const uint32_t places[2], bool parts)
{
    /* (A part's number counts from the array's start in parts, a frame's and a kept one's alike:
     * list::DrawList::PART_BASE.) */
    (void)parts;
    uint32_t n = places[1] ? places[1] : 1, from = places[0];
    if (indexed)
        wgpuRenderPassEncoderDrawIndexed(pass, count, n, first, (int32_t)base, from);
    else
        wgpuRenderPassEncoderDraw(pass, count, n, first, from);
}

static WGPUSurfaceTexture picture;

/* Return the FIFO acquisition time separately from rendering work. */
uint32_t zg_frame(const zg_frame_t *f, uint64_t tag, uint32_t height, uint32_t filter, bool profile)
{
    (void)tag, (void)profile, (void)filter;
    Reading *reading = available_reading(tag);
    scene_size(height, filter == DIRECT ? DIRECT : UPSCALE);
    need(f->n_letters <= TEXT_VERTICES && f->n_vert <= VERTICES && f->n_idx <= INDICES && f->n_line <= LINE_VERTICES && f->n_glass <= GLASS_VERTICES, "room for the frame's arrays");
    put(pos_buf, f->pos, (uint64_t)f->n_vert * 12);
    put(col_buf, f->col, (uint64_t)f->n_vert * 4);
    put(shade_buf, f->shade, (uint64_t)f->n_vert * 4);
    put(idx_buf, f->idx, (uint64_t)f->n_idx * 2);
    /* What is new in the kept arrays, to where the frame's own end. */
    for (uint32_t i = 0; i < f->n_spans; i++) {
        const zg_span *s = &f->spans[i];
        static const uint32_t stride[5] = { 12, 4, 4, 2, PLACE_BYTES };
        need(s->stream < 5 && (uint64_t)s->first + s->count <= (s->stream == 4 ? KEPT_PLACES : s->stream == 3 ? KEPT_INDICES : KEPT_VERTICES), "room for the kept arrays");
        WGPUBuffer to = s->stream == 0 ? pos_buf : s->stream == 1 ? col_buf : s->stream == 2 ? shade_buf : s->stream == 3 ? idx_buf : place_buf;
        uint64_t unit = stride[s->stream], base = s->stream == 4 ? 0 : s->stream == 3 ? INDICES : VERTICES;
        wgpuQueueWriteBuffer(queue, to, (base + s->first) * unit, (const uint8_t *)ram(f->kept[s->stream]) + s->first * unit, (s->count * unit + 3) & ~3ull);
    }
    need(f->n_parts <= PARTS, "room for the frame's parts");
    if (f->n_parts) wgpuQueueWriteBuffer(queue, place_buf, (uint64_t)KEPT_PLACES * PLACE_BYTES, ram(f->parts), (uint64_t)f->n_parts * PART_BYTES);
    if (f->n_world) {
        need(f->n_world * 4 == WORLD_WORDS, "the world's light as the shaders have it");
        wgpuQueueWriteBuffer(queue, world_buf, 0, f->world, 4 * WORLD_WORDS);
    }
    put(line_pos_buf, f->line_pos, (uint64_t)f->n_line * 12);
    put(line_col_buf, f->line_col, (uint64_t)f->n_line * 4);
    put(text_buf, f->letters, (uint64_t)f->n_letters * 24);
    put(glass_buf, f->glass, (uint64_t)f->n_glass * 24);
    /* The states' blocks first, two steps each (a lit one is longer than a
     * step): a draw's is at its state's number. */
    need((uint64_t)f->n_states * 2 * BLOCK_STEP + 4 * BLOCK_STEP <= (uint64_t)BLOCKS * BLOCK_STEP, "room for the frame's states");
    for (uint32_t i = 0; i < f->n_states; i++) {
        float *to = (float *)(stage + (size_t)i * 2 * BLOCK_STEP);
        memcpy(to, f->states[i].block, 4 * (BLOCK_WORDS + LIT_WORDS));
        memset((uint8_t *)to + 4 * (BLOCK_WORDS + LIT_WORDS), 0, 2 * BLOCK_STEP - 4 * (BLOCK_WORDS + LIT_WORDS));
#ifdef CHOPPER_Y_UP
        to[1] = -to[1], to[5] = -to[5], to[9] = -to[9], to[13] = -to[13];
#endif
    }
    staged = f->n_states * 2 * BLOCK_STEP;
    last = NULL;

    WGPUCommandEncoder encoder = wgpuDeviceCreateCommandEncoder(device, NULL);

    /* What the sun sees. */
    if (f->n_casts) {
        WGPURenderPassDepthStencilAttachment ds = WGPU_RENDER_PASS_DEPTH_STENCIL_ATTACHMENT_INIT;
        ds.view = atlas_view;
        ds.depthLoadOp = WGPULoadOp_Clear;
        ds.depthStoreOp = WGPUStoreOp_Store;
        ds.depthClearValue = 1.0f;
        WGPURenderPassDescriptor desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
        desc.depthStencilAttachment = &ds;
        if (reading) desc.timestampWrites = &begin_stamp;
        WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &desc);
        wgpuRenderPassEncoderSetVertexBuffer(pass, 0, pos_buf, 0, WGPU_WHOLE_SIZE);
        wgpuRenderPassEncoderSetVertexBuffer(pass, 1, place_buf, 0, WGPU_WHOLE_SIZE);
        wgpuRenderPassEncoderSetIndexBuffer(pass, idx_buf, WGPUIndexFormat_Uint16, 0, WGPU_WHOLE_SIZE);
        const zg_cast *now = NULL;
        uint32_t bound = 0;
        for (uint32_t i = 0; i < f->n_casts; i++) {
            const zg_cast *c = &f->casts[i];
            if (!now || now->bias[0] != c->bias[0] || now->bias[1] != c->bias[1] || !now->places[1] != !c->places[1] || now->parts != c->parts)
                wgpuRenderPassEncoderSetPipeline(pass, pipeline_of(c->parts ? K_CAST_PART : c->places[1] ? K_CAST_PLACED : K_CAST, c->bias));
            if (!now || memcmp(now->viewport, c->viewport, sizeof c->viewport)) {
                const int32_t *v = c->viewport;
                wgpuRenderPassEncoderSetViewport(pass, (float)v[0], (float)v[1], (float)v[2], (float)v[3], 0.0f, 1.0f);
                wgpuRenderPassEncoderSetScissorRect(pass, (uint32_t)v[0], (uint32_t)v[1], (uint32_t)v[2], (uint32_t)v[3]);
            }
            now = c;
            uint32_t at = block_put(c->clip, 16);
            if (i == 0 || at != bound) wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
            bound = at;
            draw(pass, c->indexed, c->first, c->count, c->base, c->places, c->parts);
        }
        wgpuRenderPassEncoderEnd(pass);
        wgpuRenderPassEncoderRelease(pass);
    }

    /* The frame. */
    {
        WGPURenderPassColorAttachment color = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        color.view = frame_view;
        color.loadOp = WGPULoadOp_Clear;
        color.storeOp = WGPUStoreOp_Store;
        color.clearValue = (WGPUColor){ f->clear[0] / 255.0, f->clear[1] / 255.0, f->clear[2] / 255.0, 0.0 };
        /* (Its depth is the frame's own: nothing reads it after.) */
        WGPURenderPassDepthStencilAttachment ds = WGPU_RENDER_PASS_DEPTH_STENCIL_ATTACHMENT_INIT;
        ds.view = frame_depth_view;
        ds.depthLoadOp = WGPULoadOp_Clear;
        ds.depthStoreOp = WGPUStoreOp_Discard;
        ds.depthClearValue = 1.0f;
        WGPURenderPassDescriptor desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
        desc.colorAttachmentCount = 1;
        desc.colorAttachments = &color;
        desc.depthStencilAttachment = &ds;
        if (reading && !f->n_casts) desc.timestampWrites = &begin_stamp;
        WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &desc);
        wgpuRenderPassEncoderSetVertexBuffer(pass, 0, pos_buf, 0, WGPU_WHOLE_SIZE);
        wgpuRenderPassEncoderSetVertexBuffer(pass, 1, col_buf, 0, WGPU_WHOLE_SIZE);
        wgpuRenderPassEncoderSetVertexBuffer(pass, 2, shade_buf, 0, WGPU_WHOLE_SIZE);
        wgpuRenderPassEncoderSetVertexBuffer(pass, 3, place_buf, 0, WGPU_WHOLE_SIZE);
        wgpuRenderPassEncoderSetIndexBuffer(pass, idx_buf, WGPUIndexFormat_Uint16, 0, WGPU_WHOLE_SIZE);
        const zg_draw *now = NULL;
        const zg_state *by = NULL;
        for (uint32_t i = 0; i < f->n_draws; i++) {
            const zg_draw *d = &f->draws[i];
            need(d->state < f->n_states, "a draw's state");
            const zg_state *st = &f->states[d->state];
            if (!now || (now->kind == K_SMOKE) != (d->kind == K_SMOKE))
                wgpuRenderPassEncoderSetBindGroup(pass, 1, d->kind == K_SMOKE ? smoke_group : atlas_group, 0, NULL);
            if (!now || now->kind != d->kind || now->bias[0] != d->bias[0] || now->bias[1] != d->bias[1]) {
                wgpuRenderPassEncoderSetPipeline(pass, pipeline_of((int)d->kind, d->bias));
                if (textured((int)d->kind))
                    wgpuRenderPassEncoderSetBindGroup(pass, 2, ground_group, 0, NULL);
            }
            if (!by || by->depth[0] != st->depth[0] || by->depth[1] != st->depth[1])
                wgpuRenderPassEncoderSetViewport(pass, 0.0f, 0.0f, (float)scene_width, (float)scene_height, st->depth[0], st->depth[1]);
            if (st != by) {
                uint32_t at = d->state * 2 * BLOCK_STEP;
                wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
            }
            now = d, by = st;
            draw(pass, d->indexed, d->first, d->count, d->base, d->places, d->kind == K_LIT_PART || d->kind == K_LIT_PART_FINE);
        }
        wgpuRenderPassEncoderEnd(pass);
        wgpuRenderPassEncoderRelease(pass);
    }

    /* Its edges blended, the drops on the windscreen (lenses over the frame
     * as it was drawn) and the HUD over it, sharp. */
    picture = (WGPUSurfaceTexture)WGPU_SURFACE_TEXTURE_INIT;
    double before = performanceNow();
    wgpuSurfaceGetCurrentTexture(surface, &picture);
    uint32_t acquired = (uint32_t)((performanceNow() - before) * 1000);
    WGPUTextureView to = NULL;
    if (picture.status == WGPUSurfaceGetCurrentTextureStatus_SuccessOptimal) {
        to = wgpuTextureCreateView(filtered ? filtered : picture.texture, NULL);
        WGPURenderPassColorAttachment color = WGPU_RENDER_PASS_COLOR_ATTACHMENT_INIT;
        color.view = to;
        color.loadOp = WGPULoadOp_Clear;
        color.storeOp = WGPUStoreOp_Store;
        WGPURenderPassDescriptor desc = WGPU_RENDER_PASS_DESCRIPTOR_INIT;
        desc.colorAttachmentCount = 1;
        desc.colorAttachments = &color;
        color.clearValue.a = 1.0;
        if (reading && !filtered) desc.timestampWrites = &end_stamp;
        WGPURenderPassEncoder pass = wgpuCommandEncoderBeginRenderPass(encoder, &desc);
        uint32_t at = 0;
        wgpuRenderPassEncoderSetPipeline(pass, fxaa_pipe);
        wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
        wgpuRenderPassEncoderSetBindGroup(pass, 1, frame_linear_group, 0, NULL);
        wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
        if (f->n_glass) {
            at = block_put(f->glass_block, BLOCK_WORDS);
            wgpuRenderPassEncoderSetPipeline(pass, drop_pipe);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
            wgpuRenderPassEncoderSetBindGroup(pass, 1, frame_nearest_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(pass, 0, glass_buf, 0, WGPU_WHOLE_SIZE);
            wgpuRenderPassEncoderDraw(pass, f->n_glass, 1, 0, 0);
        }
        if (filtered) {
            /* The lenses read the scene in pixel coordinates. Enlarge
             * after them so text and line work stay sharp. */
            wgpuRenderPassEncoderEnd(pass);
            wgpuRenderPassEncoderRelease(pass);
            at = 0;
            wgpuTextureViewRelease(to);
            color.view = to = wgpuTextureCreateView(picture.texture, NULL);
            if (reading) desc.timestampWrites = &end_stamp;
            pass = wgpuCommandEncoderBeginRenderPass(encoder, &desc);
            wgpuRenderPassEncoderSetPipeline(pass, upscale_pipe);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
            wgpuRenderPassEncoderSetBindGroup(pass, 1, filtered_group, 0, NULL);
            wgpuRenderPassEncoderDraw(pass, 3, 1, 0, 0);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
        }
        if (f->n_line) {
            at = block_put(f->line_block, BLOCK_WORDS);
            wgpuRenderPassEncoderSetPipeline(pass, line_pipe);
            wgpuRenderPassEncoderSetBindGroup(pass, 0, block_group, 1, &at);
            wgpuRenderPassEncoderSetBindGroup(pass, 1, frame_nearest_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(pass, 0, line_pos_buf, 0, WGPU_WHOLE_SIZE);
            wgpuRenderPassEncoderSetVertexBuffer(pass, 1, line_col_buf, 0, WGPU_WHOLE_SIZE);
            wgpuRenderPassEncoderDraw(pass, f->n_line, 1, 0, 0);
        }
        if (f->n_letters) {
            wgpuRenderPassEncoderSetPipeline(pass, text_pipe);
            wgpuRenderPassEncoderSetBindGroup(pass, 1, font_group, 0, NULL);
            wgpuRenderPassEncoderSetVertexBuffer(pass, 0, text_buf, 0, WGPU_WHOLE_SIZE);
            wgpuRenderPassEncoderDraw(pass, f->n_letters, 1, 0, 0);
        }
        wgpuRenderPassEncoderEnd(pass);
        wgpuRenderPassEncoderRelease(pass);
    } else {
        picture.texture = NULL;
    }

    /* The blocks, before the commands that read them. */
    if (!staged) staged = BLOCK_STEP;
    wgpuQueueWriteBuffer(queue, block_buf, 0, stage, staged);
    if (reading && to) {
        wgpuCommandEncoderResolveQuerySet(encoder, queries, 0, 2, resolved, 0);
        wgpuCommandEncoderCopyBufferToBuffer(encoder, resolved, 0, reading->buffer, 0, 16);
    }
    WGPUCommandBuffer commands = wgpuCommandEncoderFinish(encoder, NULL);
    wgpuQueueSubmit(queue, 1, &commands);
    if (reading && to) read_timing(reading, tag);
    wgpuCommandBufferRelease(commands);
    wgpuCommandEncoderRelease(encoder);
    if (to) wgpuTextureViewRelease(to);
    return acquired;
}


/* Shows what zg_frame drew. The frame's arrays were copied as it was drawn:
 * there is nothing to wait for (the mark has always passed). */
uint32_t zg_present(void)
{
    if (picture.texture) {
        wgpuSurfacePresent(surface);
        wgpuTextureRelease(picture.texture);
        picture.texture = NULL;
    }
    wgpuInstanceProcessEvents(instance);
    return 0;
}

int zg_passed(uint32_t mark)
{
    (void)mark;
    return 1;
}
