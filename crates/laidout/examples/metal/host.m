// A macOS 14+ host for Laidout's public quad stream. One upload, one instanced
// draw per frame. Metal owns command buffers and presentation callbacks.
#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <mach/mach_time.h>
#import <mach/mach.h>
#import <mach/thread_policy.h>
#import <pthread.h>
#import <pthread/qos.h>
#import <stdatomic.h>

enum { Width = 1024, Height = 768, Capacity = 8192, Buffers = 3, Drawables = 2, Warmup = 60 };
static const double period = 1.0 / 120.0;
typedef size_t (*Draw)(void *, unsigned, void *, size_t);
typedef struct {
    double requested, wake, begin, cpu, encode, submit, start, end, presented, due, target;
    size_t quads;
} Sample;

static NSString *shader =
@"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct Quad { int4 bounds; uint2 uv; uchar4 tint; uint textured; };\n"
"struct Vertex { float4 pos [[position]]; uint id [[flat]]; };\n"
"vertex Vertex vs(uint i [[instance_id]], uint v [[vertex_id]],\n"
"                 device const Quad *q [[buffer(0)]], constant float2 &size [[buffer(1)]]) {\n"
"    int4 b = q[i].bounds;\n"
"    float2 p(v == 1 || v == 4 || v == 5 ? b.z : b.x, v == 2 || v == 3 || v == 5 ? b.w : b.y);\n"
"    return {float4((p / size * 2 - 1) * float2(1,-1),0,1),i};\n"
"}\n"
"fragment float4 fs(Vertex v [[stage_in]], device const Quad *q [[buffer(0)]],\n"
"                   texture2d<float, access::read> atlas [[texture(0)]]) {\n"
"    Quad s = q[v.id];\n"
"    float4 ink = float4(s.tint) / 255.0;\n"
"    if (s.textured) ink *= atlas.read(s.uv + uint2(int2(v.pos.xy) - s.bounds.xy));\n"
"    return ink;\n"
"}\n";

static int ascending(const void *a, const void *b) {
    double x = *(const double *)a, y = *(const double *)b;
    return (x > y) - (x < y);
}
static void stats(const char *name, double *values, size_t n) {
    qsort(values,n,sizeof(double),ascending);
    printf("%-27s p50 %.3f   p95 %.3f   p99 %.3f   max %.3f ms\n", name,
           1e3*values[n/2],1e3*values[n*95/100],1e3*values[n*99/100],1e3*values[n-1]);
}

// NSRunLoop alone does not dispatch AppKit's visibility notifications.
static void serviceEvents(double duration) {
    NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny
        untilDate:[NSDate dateWithTimeIntervalSinceNow:duration]
        inMode:NSDefaultRunLoopMode dequeue:YES];
    if (event) [NSApp sendEvent:event];
    [NSApp updateWindows];
}

@interface Driver : NSObject {
@public
    Draw draw;
    void *context;
    id<MTLDevice> gpu;
    id<MTLCommandQueue> queue;
    id<MTLRenderPipelineState> pipeline;
    id<MTLTexture> texture, targets[Buffers];
    id<MTLBuffer> instances[Buffers];
    MTLRenderPassDescriptor *pass;
    dispatch_semaphore_t ready[Buffers];
    dispatch_group_t completed, shown;
    Sample *samples;
    unsigned count, limit;
    atomic_uint errors;
    __weak NSPanel *window;
    double minimumDuration;
    unsigned refreshes;
    unsigned occluded;
}
@end

@implementation Driver
- (BOOL)prepare:(const void *)pixels width:(unsigned)w height:(unsigned)h rows:(unsigned)rows {
    if (!rows || rows > h) return NO;
    gpu = MTLCreateSystemDefaultDevice();
    if (!gpu) return NO;
    queue = [gpu newCommandQueue];
    NSError *error = nil;
    id<MTLLibrary> lib = [gpu newLibraryWithSource:shader options:nil error:&error];
    if (!lib) { NSLog(@"%@",error); return NO; }
    MTLRenderPipelineDescriptor *desc = [MTLRenderPipelineDescriptor new];
    desc.vertexFunction = [lib newFunctionWithName:@"vs"];
    desc.fragmentFunction = [lib newFunctionWithName:@"fs"];
    MTLRenderPipelineColorAttachmentDescriptor *color = desc.colorAttachments[0];
    color.pixelFormat = MTLPixelFormatBGRA8Unorm;
    color.blendingEnabled = YES;
    color.sourceRGBBlendFactor = color.sourceAlphaBlendFactor = MTLBlendFactorOne;
    color.destinationRGBBlendFactor = color.destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
    pipeline = [gpu newRenderPipelineStateWithDescriptor:desc error:&error];
    if (!pipeline) { NSLog(@"%@",error); return NO; }
    MTLTextureDescriptor *atlas = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm width:w height:h mipmapped:NO];
    atlas.usage = MTLTextureUsageShaderRead;
    atlas.storageMode = MTLStorageModeShared;
    texture = [gpu newTextureWithDescriptor:atlas];
    if (!texture) return NO;
    [texture replaceRegion:MTLRegionMake2D(0,0,w,rows) mipmapLevel:0 withBytes:pixels bytesPerRow:w*4];
    pass = [MTLRenderPassDescriptor renderPassDescriptor];
    pass.colorAttachments[0].loadAction = MTLLoadActionDontCare;
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    completed = dispatch_group_create();
    shown = dispatch_group_create();
    MTLTextureDescriptor *target = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:color.pixelFormat width:Width height:Height mipmapped:NO];
    target.usage = MTLTextureUsageRenderTarget;
    target.storageMode = MTLStorageModeShared;
    for (unsigned i=0;i<Buffers;i++) {
        instances[i] = [gpu newBufferWithLength:Capacity*32 options:MTLResourceStorageModeShared];
        targets[i] = [gpu newTextureWithDescriptor:target];
        if (!instances[i] || !targets[i]) return NO;
        ready[i] = dispatch_semaphore_create(1);
    }
    return queue != nil;
}

- (void)render:(id<CAMetalDrawable>)drawable {
    unsigned index = count++, slot = index % Buffers;
    Sample *s = samples + index;
    s->wake = CACurrentMediaTime();
    dispatch_semaphore_wait(ready[slot], DISPATCH_TIME_FOREVER);
    double begin = s->begin = CACurrentMediaTime();
    uint64_t cpu = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID);
    s->quads = draw(context,index,instances[slot].contents,Capacity);
    s->cpu = (clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)-cpu)*1e-9;
    s->encode = CACurrentMediaTime()-begin;
    if (!s->quads || s->quads>Capacity) {
        atomic_fetch_add(&errors,1);
        dispatch_semaphore_signal(ready[slot]);
        return;
    }
    id<MTLCommandBuffer> cmd = [queue commandBuffer];
    pass.colorAttachments[0].texture = drawable ? drawable.texture : targets[slot];
    id<MTLRenderCommandEncoder> encoder = [cmd renderCommandEncoderWithDescriptor:pass];
    if (!encoder) {
        pass.colorAttachments[0].texture = nil;
        atomic_fetch_add(&errors,1);
        dispatch_semaphore_signal(ready[slot]);
        return;
    }
    [encoder setRenderPipelineState:pipeline];
    [encoder setVertexBuffer:instances[slot] offset:0 atIndex:0];
    float size[2] = {Width, Height};
    [encoder setVertexBytes:size length:sizeof size atIndex:1];
    [encoder setFragmentBuffer:instances[slot] offset:0 atIndex:0];
    [encoder setFragmentTexture:texture atIndex:0];
    [encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:6 instanceCount:s->quads];
    [encoder endEncoding];
    pass.colorAttachments[0].texture = nil;
    dispatch_group_enter(completed);
    [cmd addCompletedHandler:^(id<MTLCommandBuffer> c) {
        s->start = c.GPUStartTime;
        s->end = c.GPUEndTime;
        if (c.status != MTLCommandBufferStatusCompleted || s->start <= 0 || s->end <= s->start)
            atomic_fetch_add(&self->errors,1);
        dispatch_semaphore_signal(self->ready[slot]);
        dispatch_group_leave(self->completed);
    }];
    if (drawable) {
        dispatch_group_enter(shown);
        [drawable addPresentedHandler:^(id<MTLDrawable> d){
            s->presented = d.presentedTime;
            dispatch_group_leave(self->shown);
        }];
        [cmd presentDrawable:drawable afterMinimumDuration:minimumDuration];
    }
    [cmd commit];
    s->submit = CACurrentMediaTime()-begin;
}

- (void)pulse:(CADisplayLink *)link {
    if (!(window.occlusionState & NSWindowOcclusionStateVisible)) occluded++;
    refreshes++;
}

- (BOOL)compare:(const unsigned char *)reference {
    [self render:nil];
    dispatch_group_wait(completed, DISPATCH_TIME_FOREVER);
    unsigned char *pixels = malloc(Width*Height*4);
    if (!pixels || errors) { free(pixels); return NO; }
    [targets[0] getBytes:pixels bytesPerRow:Width*4 fromRegion:MTLRegionMake2D(0,0,Width,Height) mipmapLevel:0];
    unsigned maxError = 0, different = 0;
    for (unsigned i=0;i<Width*Height;i++) {
        for (unsigned j=0;j<4;j++) {
            unsigned delta = abs((int)pixels[i*4+(j==3 ? 3 : 2-j)]-reference[i*4+j]);
            maxError = MAX(maxError,delta);
            if (delta>2) different++;
        }
    }
    free(pixels);
    printf("Metal readback vs Canvas   %u pixels   max error %u/255   %u channels outside tolerance\n",Width*Height,maxError,different);
    count = 0;
    return !different && !errors;
}

// AppKit stays on the main thread. A dedicated producer samples input only
// after Metal supplies a drawable, or on absolute ticks in offscreen mode.
// No shared dispatch worker has its scheduling policy changed.
- (void)produce:(CAMetalLayer *)layer {
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    NSThread *worker = [[NSThread alloc] initWithBlock:^{
        @autoreleasepool {
            mach_timebase_info_data_t tb;
            mach_timebase_info(&tb);
            double ticks = 1e9*tb.denom/tb.numer;
            thread_time_constraint_policy_data_t policy = {
                .period = (uint32_t)(period*ticks),
                .computation = (uint32_t)(0.001*ticks),
                .constraint = (uint32_t)(0.004*ticks),
                .preemptible = TRUE,
            };
            thread_t thread = pthread_mach_thread_np(pthread_self());
            kern_return_t kr = thread_policy_set(thread, THREAD_TIME_CONSTRAINT_POLICY,
                (thread_policy_t)&policy, THREAD_TIME_CONSTRAINT_POLICY_COUNT);
            printf("Dedicated producer   %s\n",kr==KERN_SUCCESS ? "1 ms preemptible time constraint" : "interactive QoS");
            uint64_t start = mach_absolute_time();
            double origin = CACurrentMediaTime();
            double stop = origin+self->limit*period*1.5+2;
            while (self->count < self->limit && !atomic_load(&self->errors)) @autoreleasepool {
                unsigned index = self->count;
                Sample *sample = self->samples + index;
                id<CAMetalDrawable> drawable = nil;
                double scheduled;
                if (layer) {
                    sample->requested = CACurrentMediaTime();
                    if (sample->requested >= stop) break;
                    drawable = [layer nextDrawable];
                    if (!drawable) break;
                    scheduled = CACurrentMediaTime();
                } else {
                    scheduled = origin+index*period;
                    mach_wait_until(start+(uint64_t)(index*period*ticks));
                }
                sample->target = scheduled+period;
                sample->due = scheduled+(layer ? Drawables : Buffers)*period;
                [self render:drawable];
            }
            if (kr==KERN_SUCCESS) {
                thread_standard_policy_data_t standard = {0};
                thread_policy_set(thread, THREAD_STANDARD_POLICY,(thread_policy_t)&standard,THREAD_STANDARD_POLICY_COUNT);
            }
        }
        dispatch_semaphore_signal(done);
    }];
    worker.qualityOfService = NSQualityOfServiceUserInteractive;
    [worker start];
    // The Rust scene stays exclusively borrowed until the producer returns.
    while (dispatch_semaphore_wait(done,DISPATCH_TIME_NOW)) @autoreleasepool {
        serviceEvents(0.035);
    }
}

- (int)run:(BOOL)display {
    printf("%s   %dx%d   %u measured frames   %s\n", gpu.name.UTF8String, Width,Height,limit-Warmup,
           display ? "CAMetalLayer, two drawables, paced presentation" : "paced offscreen, triple buffered");
    if (display) {
        NSScreen *screen = [NSScreen mainScreen];
        if (!screen) return 2;
        // The panel's actual refresh interval can be a few microseconds
        // shorter than nominal. A full nominal minimum can exclude the
        // next vblank. Allow 0.1 ms for phase jitter only where display
        // sync already caps delivery at 120 Hz. Deadlines stay at 1/120 s.
        minimumDuration = screen.maximumFramesPerSecond == 120 ? period-0.0001 : period;
        printf("Minimum presentation interval %.4f ms\n",minimumDuration*1000);
        CGFloat scale = screen.backingScaleFactor;
        printf("Screen %s   maximum %ld Hz\n", screen.localizedName.UTF8String,(long)screen.maximumFramesPerSecond);
        NSRect bounds = NSMakeRect(0,0,Width/scale,Height/scale);
        NSPanel *panel = [[NSPanel alloc] initWithContentRect:bounds styleMask:NSWindowStyleMaskBorderless|NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO screen:screen];
        window = panel;
        panel.level = NSFloatingWindowLevel;
        panel.title = @"Laidout   /   Metal   /   120 Hz";
        // The first instance fills the drawable. No window chrome, shadow
        // or alpha blending with the desktop is needed for a text surface.
        panel.opaque = YES;
        panel.hasShadow = NO;
        panel.animationBehavior = NSWindowAnimationBehaviorNone;
        panel.releasedWhenClosed = NO;
        panel.hidesOnDeactivate = NO;
        panel.ignoresMouseEvents = YES;
        CAMetalLayer *layer = [CAMetalLayer layer];
        layer.device = gpu;
        layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        layer.framebufferOnly = YES;
        layer.opaque = YES;
        layer.presentsWithTransaction = NO;
        layer.displaySyncEnabled = YES;
        // Keep a spare instance buffer but avoid queueing a third frame of
        // stale input. Acquire the drawable before sampling the scene.
        layer.maximumDrawableCount = Drawables;
        layer.contentsScale = scale;
        layer.drawableSize = CGSizeMake(Width,Height);
        panel.contentView.layer = layer;
        panel.contentView.wantsLayer = YES;
        [panel setFrameTopLeftPoint:NSMakePoint(NSMaxX(screen.visibleFrame)-bounds.size.width-16,NSMaxY(screen.visibleFrame)-16)];
        panel.collectionBehavior = NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;
        [panel orderFrontRegardless];
        [CATransaction flush];
        double showTimeout = CACurrentMediaTime()+1;
        while (!(panel.occlusionState & NSWindowOcclusionStateVisible) && CACurrentMediaTime()<showTimeout) {
            serviceEvents(period);
        }
        printf("Panel visible %d  occluded %d\n",panel.visible,!(panel.occlusionState & NSWindowOcclusionStateVisible));
        // The window link requests the refresh rate and observes visibility.
        // Its callback is not a frame clock. Acquire from Metal on a serial
        // producer so a delayed event-loop tick cannot drop a submission.
        CADisplayLink *link = [panel displayLinkWithTarget:self selector:@selector(pulse:)];
        link.preferredFrameRateRange = CAFrameRateRangeMake(120,120,120);
        [link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
        double timeout = CACurrentMediaTime()+1;
        while (refreshes<10 && CACurrentMediaTime()<timeout) serviceEvents(period);
        [self produce:layer];
        printf("%u independent display callbacks, %u frames\n",refreshes,count);
        timeout = CACurrentMediaTime()+2;
        while (dispatch_group_wait(shown,DISPATCH_TIME_NOW) && CACurrentMediaTime()<timeout) @autoreleasepool {
            serviceEvents(period);
        }
        long pending = dispatch_group_wait(shown,DISPATCH_TIME_NOW);
        [link invalidate];
        dispatch_group_wait(completed,DISPATCH_TIME_FOREVER);
        [panel close];
        if (!refreshes || pending || count!=limit) {
            fprintf(stderr,"Incomplete presentation %u/%u, callbacks pending %ld\n",count,limit,pending);
            return 2;
        }
    } else {
        [self produce:nil];
        dispatch_group_wait(completed,DISPATCH_TIME_FOREVER);
    }
    if (errors || count!=limit) {
        fprintf(stderr,"Metal draw failed or exceeded workspace at %u/%u\n",count,limit);
        return 2;
    }
    return [self report:display];
}

- (int)report:(BOOL)display {
    unsigned n=count-Warmup, late=0, lateTarget=0, gaps=0, omitted=0, over=0, targetGaps=0;
    double *values=malloc(sizeof(double)*n);
    if (!values) return 2;
    Sample *p=samples+Warmup;
    size_t quads=0;
    // Include the transition into the first measured frame. An omitted
    // anchor or an out-of-order presentation must fail the whole run.
    double first=display ? samples[Warmup-1].presented : 0;
    double last=first;
    unsigned intervals=0, shortIntervals=0, readyBeforePrevious=0;
    if (display && !(first>0)) {
        fprintf(stderr,"Missing presentation at end of warmup\n");
        free(values);
        return 2;
    }
    const char *path=getenv("LAIDOUT_FRAME_CSV");
    FILE *log=path ? fopen(path,"w") : NULL;
    if (path && !log) { perror("frame CSV"); free(values); return 2; }
    if (log) fprintf(log,"frame,instances,thread_cpu_s,encode_s,submit_s,gpu_start_s,gpu_end_s,target_s,due_s,presented_s,wake_s,begin_s,requested_s,previous_presented_s\n");
    for (unsigned i=0;i<n;i++) {
        Sample *s=&p[i];
        if (log) fprintf(log,"%u,%zu,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f\n",i,s->quads,s->cpu,s->encode,s->submit,s->start,s->end,s->target,s->due,s->presented,s->wake,s->begin,s->requested,last);
        quads+=s->quads;
        if (s->end>s->due) late++;
        if (s->end>s->target) lateTarget++;
        if (s->submit>period) over++;
        if (display) {
            if (!(s->presented>last) || s->presented<s->end) omitted++;
            else {
                double delta = s->presented-last;
                if (delta>period*1.5) {
                    gaps++;
                    if (s->end<=last) readyBeforePrevious++;
                }
                if (delta<period*0.5) shortIntervals++;
                last=s->presented;
            }
            if (s->target-(s-1)->target>period*1.5) targetGaps++;
        }
    }
    if (log) {
        int failed = ferror(log);
        if (fclose(log) || failed) { free(values); return 2; }
    }
    printf("Mean %.1f instances   %u GPU errors   %u submissions over 8.33 ms   %u GPU deadline misses\n",
           (double)quads/n,atomic_load(&errors),over,late);
    printf("%u GPU completions over 8.33 ms from %s\n",lateTarget,display ? "drawable acquisition" : "scheduled start");
#define REPORT(name,value) do {for(unsigned i=0;i<n;i++) values[i]=(value); stats(name,values,n);} while(0)
    if (display) REPORT("Waiting for drawable",p[i].target-period-p[i].requested);
    else REPORT("Wake delay",p[i].wake-p[i].target+period);
    REPORT("Instance buffer wait",p[i].begin-p[i].wake);
    REPORT("Rust thread CPU",p[i].cpu);
    REPORT("Rust wall time",p[i].encode);
    REPORT("Through Metal submission",p[i].submit);
    REPORT("GPU start minus submit",p[i].start-p[i].begin-p[i].submit);
    REPORT("GPU execution",p[i].end-p[i].start);
    if (display) {
        REPORT("Acquisition to GPU end",p[i].end-p[i].target+period);
        if (!omitted) {
            REPORT("GPU end to presentation",p[i].presented-p[i].end);
            REPORT("Draw start to presentation",p[i].presented-p[i].begin);
        }
    }
    else REPORT("Scheduled start to GPU end",p[i].end-p[i].target+period);
    double elapsed=p[n-1].end-p[0].end;
    if (display) {
        elapsed=last-first;
        double previous=first;
        for (unsigned i=0;i<n;i++) {
            if (!(p[i].presented>previous) || p[i].presented<p[i].end) continue;
            values[intervals++]=p[i].presented-previous;
            previous=p[i].presented;
        }
        if (intervals) stats("Presentation interval",values,intervals);
        printf("%u intervals   %u short intervals   %u gaps ready before the previous presentation\n",
               intervals,shortIntervals,readyBeforePrevious);
        printf("%u occluded callbacks   thermal state %ld\n",occluded,(long)NSProcessInfo.processInfo.thermalState);
        printf("%u omitted   %u presentation gaps >12.5 ms   %u acquisition gaps >12.5 ms\n",omitted,gaps,targetGaps);
    }
    free(values);
    double rate=elapsed>0 ? (display ? intervals : n-1)/elapsed : 0;
    printf("%s %.3f Hz over %.3f seconds\n",display?"Displayed":"Completed",rate,elapsed);
    return errors || occluded || omitted || gaps || shortIntervals || late || over || lateTarget || elapsed<=0 || rate<119.5 ? 1 : 0;
}
- (void)dealloc { free(samples); }
@end

int run_metal(void *context, Draw draw, const unsigned char *rgba,unsigned w,unsigned h,unsigned rows,
              const unsigned char *reference,unsigned frames,bool display) {
    @autoreleasepool {
        setbuf(stdout,NULL);
        pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE,0);
        Driver *driver=[Driver new];
        driver->context=context;
        driver->draw=draw;
        driver->limit=frames+Warmup;
        driver->samples=calloc(driver->limit,sizeof(Sample));
        if (!driver->samples || ![driver prepare:rgba width:w height:h rows:rows] || ![driver compare:reference]) return 2;
        id activity=[NSProcessInfo.processInfo beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical reason:@"Measuring text frame delivery"];
        // Both timings run as an AppKit application. The offscreen case
        // exercises the same desktop environment without opening a panel.
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [NSApp finishLaunching];
        int result = [driver run:display];
        [NSProcessInfo.processInfo endActivity:activity];
        return result;
    }
}
