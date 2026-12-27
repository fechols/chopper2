/* Included by the shared WebGPU renderer. Measure from the beginning of
 * the first pass to the end of the HUD. Never wait for a readback in draw.
 * Each timing retains the quality generation of the frame it describes. */
enum { READBACKS = 4 };
static WGPUQuerySet queries;
static WGPUBuffer resolved;
static WGPUPassTimestampWrites begin_stamp = WGPU_PASS_TIMESTAMP_WRITES_INIT;
static WGPUPassTimestampWrites end_stamp = WGPU_PASS_TIMESTAMP_WRITES_INIT;
typedef struct {
    WGPUBuffer buffer;
    uint64_t tag, ns;
} Reading;
static Reading readings[READBACKS];

static void timer_init(void)
{
    if (!wgpuDeviceHasFeature(device, WGPUFeatureName_TimestampQuery)) {
        puts("Chopper 2: adapting to frame intervals");
        return;
    }
    WGPUQuerySetDescriptor desc = WGPU_QUERY_SET_DESCRIPTOR_INIT;
    desc.type = WGPUQueryType_Timestamp;
    desc.count = 2;
    queries = wgpuDeviceCreateQuerySet(device, &desc);
    begin_stamp.querySet = end_stamp.querySet = queries;
    begin_stamp.beginningOfPassWriteIndex = 0;
    end_stamp.endOfPassWriteIndex = 1;
    resolved = buffer_make(256, WGPUBufferUsage_QueryResolve | WGPUBufferUsage_CopySrc);
    for (int i = 0; i < READBACKS; i++)
        readings[i].buffer = buffer_make(16, WGPUBufferUsage_MapRead);
    puts("Chopper 2: GPU timestamps enabled");
}

static Reading *available_reading(uint64_t tag)
{
    if (queries && tag)
        for (int i = 0; i < READBACKS; i++)
            if (!readings[i].tag) return &readings[i];
    return NULL;
}

static void measured(WGPUMapAsyncStatus status, WGPUStringView msg, void *user, void *unused)
{
    (void)msg;
    (void)unused;
    Reading *r = user;
    if (status == WGPUMapAsyncStatus_Success) {
        const uint64_t *times = wgpuBufferGetConstMappedRange(r->buffer, 0, 16);
        if (times && times[1] > times[0]) r->ns = times[1] - times[0];
        wgpuBufferUnmap(r->buffer);
    }
    if (!r->ns) r->tag = 0;
}

static void read_timing(Reading *r, uint64_t tag)
{
    WGPUBufferMapCallbackInfo cb = WGPU_BUFFER_MAP_CALLBACK_INFO_INIT;
    cb.mode = WGPUCallbackMode_AllowProcessEvents;
    cb.callback = measured;
    cb.userdata1 = r;
    r->tag = tag;
    if (!wgpuBufferMapAsync(r->buffer, WGPUMapMode_Read, 0, 16, cb).id) r->tag = 0;
}

int zg_gpu_time(uint64_t *tag, uint64_t *ns)
{
    if (!queries) return -1;
    for (int i = 0; i < READBACKS; i++) {
        Reading *r = &readings[i];
        if (r->ns) {
            *tag = r->tag;
            *ns = r->ns;
            r->tag = r->ns = 0;
            return 1;
        }
    }
    return 0;
}
