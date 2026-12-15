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
#include "cadence.h"

enum { Width = 1024, Height = 768, Capacity = 8192, Buffers = 3, PanelDrawables = 2, Warmup = 60 };
typedef enum { Offscreen, Panel, Fullscreen } Mode;
typedef size_t (*Draw)(void *, unsigned, void *, size_t);
typedef struct {
    double requested, wake, begin, cpu, encode, submit, start, end, presented, due, target, deadline, notified;
    size_t quads;
    NSUInteger drawableID;
} Sample;
typedef struct {
    double observed, framebuffer, timestamp, target;
    BOOL visible, transition;
} DisplaySample;

static NSString *shader =
@"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct Quad { int4 bounds; uint2 uv; uchar4 tint; uint textured; };\n"
"struct Vertex { float4 pos [[position]]; uint id [[flat]]; float2 pixel; };\n"
"vertex Vertex vs(uint i [[instance_id]], uint v [[vertex_id]],\n"
"                 device const Quad *q [[buffer(0)]], constant float2 &size [[buffer(1)]]) {\n"
"    int4 b = q[i].bounds;\n"
"    float2 p(v == 1 || v == 4 || v == 5 ? b.z : b.x, v == 2 || v == 3 || v == 5 ? b.w : b.y);\n"
"    return {float4((p / size * 2 - 1) * float2(1,-1),0,1),i,p};\n"
"}\n"
"fragment float4 fs(Vertex v [[stage_in]], device const Quad *q [[buffer(0)]],\n"
"                   texture2d<float, access::read> atlas [[texture(0)]]) {\n"
"    Quad s = q[v.id];\n"
"    float4 ink = float4(s.tint) / 255.0;\n"
"    if (s.textured) ink *= atlas.read(s.uv + uint2(int2(v.pixel) - s.bounds.xy));\n"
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
    if (event.type == NSEventTypeKeyDown && event.keyCode == 53 &&
        (event.window.styleMask & NSWindowStyleMaskFullScreen)) {
        [event.window toggleFullScreen:nil];
    } else if (event) {
        [NSApp sendEvent:event];
    }
    [NSApp updateWindows];
}

// Keep the text on whole pixels at any backing scale. The shader interpolates
// source pixels independently of the viewport origin and magnification.
static MTLViewport viewport(NSUInteger width, NSUInteger height) {
    NSUInteger scale = MIN(width / Width, height / Height);
    NSUInteger w = Width * scale, h = Height * scale;
    return (MTLViewport){(width-w)/2, (height-h)/2, w, h, 0, 1};
}

@interface Driver : NSObject <CAMetalDisplayLinkDelegate, NSWindowDelegate> {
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
    Mode mode;
    __weak NSWindow *window;
    BOOL entered, exited;
    atomic_bool canceled;
    unsigned refreshes;
    unsigned occluded, occlusions;
    BOOL monitoring;
    DisplaySample *displaySamples;
    unsigned displayCount, displayCapacity;
}
@end

@implementation Driver
- (void)windowDidEnterFullScreen:(NSNotification *)note { entered=YES; }
- (void)windowWillExitFullScreen:(NSNotification *)note { canceled=true; }
- (void)windowDidExitFullScreen:(NSNotification *)note { exited=YES; }
- (void)windowWillClose:(NSNotification *)note { canceled=true; }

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
    pass.colorAttachments[0].loadAction = mode==Fullscreen ? MTLLoadActionClear : MTLLoadActionDontCare;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(19./255,24./255,36./255,1);
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    completed = dispatch_group_create();
    shown = dispatch_group_create();
    MTLTextureDescriptor *target = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:color.pixelFormat width:Width height:Height mipmapped:NO];
    target.usage = MTLTextureUsageRenderTarget;
    target.storageMode = MTLStorageModeShared;
    for (unsigned i=0;i<Buffers;i++) {
        instances[i] = [gpu newBufferWithLength:Capacity*32 options:MTLResourceStorageModeShared];
        if (!instances[i]) return NO;
        if (mode==Offscreen || (mode==Panel && !i)) {
            targets[i] = [gpu newTextureWithDescriptor:target];
            if (!targets[i]) return NO;
        }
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
    id<MTLTexture> output = drawable ? drawable.texture : targets[slot];
    pass.colorAttachments[0].texture = output;
    id<MTLRenderCommandEncoder> encoder = [cmd renderCommandEncoderWithDescriptor:pass];
    if (!encoder) {
        pass.colorAttachments[0].texture = nil;
        atomic_fetch_add(&errors,1);
        dispatch_semaphore_signal(ready[slot]);
        return;
    }
    if (mode==Fullscreen) [encoder setViewport:viewport(output.width,output.height)];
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
        s->drawableID = drawable.drawableID;
        dispatch_group_enter(shown);
        [drawable addPresentedHandler:^(id<MTLDrawable> d){
            s->presented = d.presentedTime;
            s->notified = CACurrentMediaTime();
            dispatch_group_leave(self->shown);
        }];
        // CAMetalDisplayLink already supplies a timed drawable. Adding a
        // second presentation constraint can defer it to a later refresh.
        if (mode==Panel) [cmd presentDrawable:drawable afterMinimumDuration:period];
    }
    [cmd commit];
    if (drawable && mode==Fullscreen) {
        // Register the swap before returning the display-link update. Wait
        // only for scheduling so the drawable knows about the pending draw.
        [cmd waitUntilScheduled];
        [drawable present];
    }
    s->submit = CACurrentMediaTime()-begin;
}

// These observations belong to the main thread. A display-link pulse or a
// framebuffer update alone cannot certify that this layer was presented.
- (void)recordDisplay:(CADisplayLink *)link visible:(BOOL)visible {
    if (!displaySamples) return;
    if (displayCount==displayCapacity) {
        atomic_fetch_add(&errors,1);
        return;
    }
    displaySamples[displayCount++] = (DisplaySample){
        CACurrentMediaTime(), window.screen.lastDisplayUpdateTimestamp,
        link.timestamp, link.targetTimestamp, visible, link==nil
    };
}

- (void)windowDidChangeOcclusionState:(NSNotification *)note {
    if (!monitoring) return;
    BOOL visible = (window.occlusionState & NSWindowOcclusionStateVisible) != 0;
    if (!visible) occlusions++;
    [self recordDisplay:nil visible:visible];
}

- (void)pulse:(CADisplayLink *)link {
    BOOL visible = (window.occlusionState & NSWindowOcclusionStateVisible) != 0;
    if (!visible) occluded++;
    [self recordDisplay:link visible:visible];
    refreshes++;
}

- (BOOL)writeDisplaySamples:(const char *)path {
    FILE *log=fopen(path,"w");
    if (!log) { perror("display CSV"); return NO; }
    fprintf(log,"observed_s,framebuffer_s,link_s,target_s,visible,transition\n");
    for (unsigned i=0;i<displayCount;i++) {
        DisplaySample *s=displaySamples+i;
        fprintf(log,"%.9f,%.9f,%.9f,%.9f,%d,%d\n",s->observed,s->framebuffer,
                s->timestamp,s->target,s->visible,s->transition);
    }
    int failed=ferror(log);
    return fclose(log)==0 && !failed;
}

- (BOOL)compare:(const unsigned char *)reference {
    [self render:nil];
    dispatch_group_wait(completed, DISPATCH_TIME_FOREVER);
    NSUInteger w=targets[0].width, h=targets[0].height;
    unsigned char *pixels = malloc(w*h*4);
    if (!pixels || errors) { free(pixels); return NO; }
    [targets[0] getBytes:pixels bytesPerRow:w*4 fromRegion:MTLRegionMake2D(0,0,w,h) mipmapLevel:0];
    MTLViewport box=viewport(w,h);
    NSUInteger scale=box.width/Width;
    const unsigned char matte[4]={19,24,36,255};
    unsigned maxError = 0, different = 0;
    for (NSUInteger y=0;y<h;y++) {
        for (NSUInteger x=0;x<w;x++) {
            const unsigned char *expected=matte;
            if (x>=box.originX && x<box.originX+box.width && y>=box.originY && y<box.originY+box.height) {
                NSUInteger col=(x-(NSUInteger)box.originX)/scale, row=(y-(NSUInteger)box.originY)/scale;
                expected=reference+4*(row*Width+col);
            }
            for (unsigned j=0;j<4;j++) {
                unsigned delta = abs((int)pixels[(y*w+x)*4+(j==3 ? 3 : 2-j)]-expected[j]);
                maxError = MAX(maxError,delta);
                if (delta>2) different++;
            }
        }
    }
    free(pixels);
    printf("Metal readback vs Canvas   %lu pixels   max error %u/255   %u channels outside tolerance\n",w*h,maxError,different);
    count = 0;
    return !different && !errors;
}

// The Metal link owns the drawable queue. The callback, CPU budget and
// presentation target are distinct clocks. Only presentedTime counts as shown.
- (void)metalDisplayLink:(CAMetalDisplayLink *)link needsUpdate:(CAMetalDisplayLinkUpdate *)update {
    if (count>=limit || canceled || errors) return;
    Sample *sample = samples + count;
    sample->requested = CACurrentMediaTime();
    id<CAMetalDrawable> drawable = update.drawable;
    sample->target = CACurrentMediaTime()+period;
    sample->deadline = update.targetTimestamp;
    sample->due = update.targetPresentationTimestamp;
    if (!drawable || !(sample->due>0) || !(sample->deadline>0)) {
        atomic_fetch_add(&errors,1);
        return;
    }
    [self render:drawable];
}

- (void)driveDisplay:(CAMetalLayer *)layer until:(double)stop {
    NSRunLoop *loop = NSRunLoop.currentRunLoop;
    CAMetalDisplayLink *link = [[CAMetalDisplayLink alloc] initWithMetalLayer:layer];
    link.preferredFrameRateRange = CAFrameRateRangeMake(120,120,120);
    link.preferredFrameLatency = 1;
    link.delegate = self;
    [link addToRunLoop:loop forMode:NSDefaultRunLoopMode];
    while (count<limit && !errors && !canceled && CACurrentMediaTime()<stop) @autoreleasepool {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode,0.035,true);
    }
    // Invalidation can discard the last queued drawable even after GPU
    // completion. Service the link through its final presentation callback.
    stop = CACurrentMediaTime()+2;
    while (dispatch_group_wait(shown,DISPATCH_TIME_NOW) && !canceled && CACurrentMediaTime()<stop) @autoreleasepool {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode,period,true);
    }
    [link invalidate];
}

- (void)drivePanelOrOffscreen:(CAMetalLayer *)layer ticks:(double)ticks until:(double)stop {
    uint64_t start = mach_absolute_time();
    double origin = CACurrentMediaTime();
    while (count<limit && !errors && !canceled) @autoreleasepool {
        unsigned index = count;
        Sample *sample = samples + index;
        id<CAMetalDrawable> drawable = nil;
        double scheduled;
        if (layer) {
            sample->requested = CACurrentMediaTime();
            if (sample->requested>=stop) break;
            drawable = [layer nextDrawable];
            if (!drawable) break;
            scheduled = CACurrentMediaTime();
        } else {
            scheduled = origin+index*period;
            mach_wait_until(start+(uint64_t)(index*period*ticks));
        }
        sample->target = scheduled+period;
        sample->due = scheduled+(layer ? PanelDrawables : Buffers)*period;
        [self render:drawable];
    }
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
            double stop = CACurrentMediaTime()+self->limit*period*1.5+2;
            if (self->mode==Fullscreen) [self driveDisplay:layer until:stop];
            else [self drivePanelOrOffscreen:layer ticks:ticks until:stop];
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

- (BOOL)enterFullscreen:(NSWindow *)surface layer:(CAMetalLayer *)layer {
    surface.delegate = self;
    surface.collectionBehavior = NSWindowCollectionBehaviorFullScreenPrimary;
    [surface center];
    [surface makeKeyAndOrderFront:nil];
    [NSApp activate];
    [surface toggleFullScreen:nil];
    double stop = CACurrentMediaTime()+5;
    while (!entered && !canceled && CACurrentMediaTime()<stop) serviceEvents(period);
    if (!entered || canceled) return NO;
    CGSize size = [surface.contentView convertSizeToBacking:surface.contentView.bounds.size];
    if (size.width<Width || size.height<Height) return NO;
    layer.drawableSize = size;
    printf("Full screen   %.0fx%.0f backing pixels   %.0fx integer scale   Escape to cancel\n",
           size.width,size.height,viewport(size.width,size.height).width/Width);
    MTLTextureDescriptor *target = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:layer.pixelFormat
        width:size.width height:size.height mipmapped:NO];
    target.usage = MTLTextureUsageRenderTarget;
    target.storageMode = MTLStorageModeShared;
    targets[0] = [gpu newTextureWithDescriptor:target];
    return targets[0]!=nil;
}

- (int)run:(const unsigned char *)reference {
    BOOL display = mode!=Offscreen, fullscreen = mode==Fullscreen;
    if (!fullscreen && ![self compare:reference]) return 2;
    printf("%s   %dx%d   %u measured frames   %s\n", gpu.name.UTF8String, Width,Height,limit-Warmup,
           fullscreen ? "CAMetalLayer, full screen, CAMetalDisplayLink" :
           display ? "CAMetalLayer, two drawables, paced presentation" : "paced offscreen, triple buffered");
    if (display) {
        NSScreen *screen = [NSScreen mainScreen];
        if (!screen) return 2;
        CGFloat scale = screen.backingScaleFactor;
        printf("Screen %s   maximum %ld Hz\n", screen.localizedName.UTF8String,(long)screen.maximumFramesPerSecond);
        NSRect bounds = NSMakeRect(0,0,Width/scale,Height/scale);
        NSWindow *panel;
        if (fullscreen) {
            panel = [[NSWindow alloc] initWithContentRect:bounds
                styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskResizable|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable
                backing:NSBackingStoreBuffered defer:NO screen:screen];
        } else {
            panel = [[NSPanel alloc] initWithContentRect:bounds
                styleMask:NSWindowStyleMaskBorderless|NSWindowStyleMaskNonactivatingPanel
                backing:NSBackingStoreBuffered defer:NO screen:screen];
            panel.level = NSFloatingWindowLevel;
            panel.ignoresMouseEvents = YES;
        }
        window = panel;
        panel.title = @"Laidout   /   Metal   /   120 Hz";
        // The scene is fully opaque, including the full-screen margins.
        panel.opaque = YES;
        panel.hasShadow = NO;
        panel.animationBehavior = NSWindowAnimationBehaviorNone;
        panel.releasedWhenClosed = NO;
        panel.hidesOnDeactivate = NO;
        CAMetalLayer *layer = [CAMetalLayer layer];
        layer.device = gpu;
        layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        layer.framebufferOnly = YES;
        layer.opaque = YES;
        layer.presentsWithTransaction = NO;
        layer.displaySyncEnabled = YES;
        layer.maximumDrawableCount = fullscreen ? Buffers : PanelDrawables;
        layer.contentsScale = scale;
        layer.drawableSize = CGSizeMake(Width,Height);
        panel.contentView.layer = layer;
        panel.contentView.wantsLayer = YES;
        if (fullscreen) {
            if (![self enterFullscreen:panel layer:layer] || ![self compare:reference]) {
                fprintf(stderr,"Cannot validate the full-screen Metal surface\n");
                [panel close];
                return 2;
            }
            targets[0] = nil;
        } else {
            [panel setFrameTopLeftPoint:NSMakePoint(NSMaxX(screen.visibleFrame)-bounds.size.width-16,NSMaxY(screen.visibleFrame)-16)];
            // The panel never takes focus. Keep its layer ordered across
            // Space changes without depending on an activation event.
            panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
            panel.delegate = self;
            [panel orderFrontRegardless];
        }
        [CATransaction flush];
        double showTimeout = CACurrentMediaTime()+1;
        while (!(panel.occlusionState & NSWindowOcclusionStateVisible) && CACurrentMediaTime()<showTimeout) {
            serviceEvents(period);
        }
        printf("Panel visible %d  occluded %d\n",panel.visible,!(panel.occlusionState & NSWindowOcclusionStateVisible));
        if (!(panel.occlusionState & NSWindowOcclusionStateVisible)) {
            [panel close];
            return 2;
        }
        const char *displayPath=getenv("LAIDOUT_DISPLAY_CSV");
        if (displayPath) {
            const char *framePath=getenv("LAIDOUT_FRAME_CSV");
            if (framePath && !strcmp(framePath,displayPath)) {
                fprintf(stderr,"Use distinct frame and display CSV paths\n");
                [panel close];
                return 2;
            }
            displayCapacity=2*limit+1024;
            displaySamples=calloc(displayCapacity,sizeof(DisplaySample));
            if (!displaySamples) { [panel close]; return 2; }
        }
        monitoring=YES;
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
        monitoring=NO;
        dispatch_group_wait(completed,DISPATCH_TIME_FOREVER);
        BOOL interrupted = canceled;
        if (fullscreen && !interrupted) {
            [panel toggleFullScreen:nil];
            timeout = CACurrentMediaTime()+3;
            while (!exited && CACurrentMediaTime()<timeout) serviceEvents(period);
        }
        [panel close];
        if (displayPath && ![self writeDisplaySamples:displayPath]) return 2;
        if (interrupted || !refreshes || pending || count!=limit) {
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
    unsigned n=count-Warmup, late=0, lateTarget=0, over=0, targetGaps=0;
    unsigned lateCommits=0, lateDisplays=0;
    double *values=malloc(sizeof(double)*n);
    if (!values) return 2;
    Sample *p=samples+Warmup;
    size_t quads=0;
    // Include the transition into the first measured frame. An omitted
    // anchor or an out-of-order presentation must fail the whole run.
    double first=display ? samples[Warmup-1].presented : 0;
    Cadence cadence={.last=first};
    if (display && !(first>0 && isfinite(first) && first>=samples[Warmup-1].end)) {
        fprintf(stderr,"Missing presentation at end of warmup\n");
        free(values);
        return 2;
    }
    const char *path=getenv("LAIDOUT_FRAME_CSV");
    FILE *log=path ? fopen(path,"w") : NULL;
    if (path && !log) { perror("frame CSV"); free(values); return 2; }
    if (log) fprintf(log,"frame,instances,thread_cpu_s,encode_s,submit_s,gpu_start_s,gpu_end_s,target_s,due_s,presented_s,wake_s,begin_s,requested_s,previous_presented_s,commit_deadline_s,presentation_callback_s,drawable_id\n");
    for (unsigned i=0;i<n;i++) {
        Sample *s=&p[i];
        if (log) fprintf(log,"%u,%zu,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%.9f,%lu\n",i,s->quads,s->cpu,s->encode,s->submit,s->start,s->end,s->target,s->due,s->presented,s->wake,s->begin,s->requested,cadence.last,s->deadline,s->notified,(unsigned long)s->drawableID);
        quads+=s->quads;
        if (s->end>s->due) late++;
        if (s->end>s->target) lateTarget++;
        if (s->submit>period) over++;
        if (display) {
            observe(&cadence,s->presented,s->end);
            if (mode==Fullscreen && s->presented-s->due>0.25*period) lateDisplays++;
            if (mode==Fullscreen && s->begin+s->submit>s->deadline) lateCommits++;
            if (s->target-(s-1)->target>period*1.25) targetGaps++;
        }
    }
    if (log) {
        int failed = ferror(log);
        if (fclose(log) || failed) { free(values); return 2; }
    }
    unsigned omitted=cadence.skipped+cadence.invalid;
    printf("Mean %.1f instances   %u GPU errors   %u submissions over 8.33 ms   %u GPU deadline misses\n",
           (double)quads/n,atomic_load(&errors),over,late);
    printf("%u GPU completions over 8.33 ms from %s\n",lateTarget,display ? "drawable acquisition" : "scheduled start");
#define REPORT(name,value) do {for(unsigned i=0;i<n;i++) values[i]=(value); stats(name,values,n);} while(0)
    if (mode==Fullscreen) {
        REPORT("Callback to drawable",p[i].target-period-p[i].requested);
        REPORT("Commit deadline margin",p[i].deadline-p[i].begin-p[i].submit);
        if (!omitted) REPORT("Presented minus link target",p[i].presented-p[i].due);
        printf("%u commits past link deadline   %u presentations past target by over 1/4 period\n",lateCommits,lateDisplays);
    }
    else if (display) REPORT("Waiting for drawable",p[i].target-period-p[i].requested);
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
            REPORT("Presentation callback lag",p[i].notified-p[i].presented);
        }
    }
    else REPORT("Scheduled start to GPU end",p[i].end-p[i].target+period);
    double elapsed=p[n-1].end-p[0].end;
    if (display) {
        elapsed=cadence.last-first;
        unsigned intervals=0;
        double previous=first;
        for (unsigned i=0;i<n;i++) {
            Interval kind=classify(previous,p[i].presented,p[i].end);
            if (kind==Missing || kind==Skipped) continue;
            values[intervals++]=p[i].presented-previous;
            previous=p[i].presented;
        }
        if (intervals) stats("Presentation interval",values,intervals);
        printf("%u intervals   %u short intervals   %u gaps ready before the previous presentation\n",
               intervals,cadence.early,cadence.readyBeforePrevious);
        printf("%u occluded callbacks   %u visibility losses   thermal state %ld\n",occluded,occlusions,(long)NSProcessInfo.processInfo.thermalState);
        printf("%u omitted   %u presentation gaps >1.25 periods   %u acquisition gaps >1.25 periods\n",omitted,cadence.late,targetGaps);
        printf("%u skipped   %u invalid timestamps   %u consecutive skips at most   %u gaps after skips\n",
               cadence.skipped,cadence.invalid,cadence.longestSkipRun,cadence.gapsAfterSkips);
    }
    free(values);
    double rate=elapsed>0 ? (display ? cadence.intervals : n-1)/elapsed : 0;
    printf("%s %.3f Hz over %.3f seconds\n",display?"Displayed":"Completed",rate,elapsed);
    return errors || occluded || occlusions || omitted || cadence.late || cadence.early || late || over || lateTarget || elapsed<=0 || rate<119.5 ? 1 : 0;
}
- (void)dealloc { free(displaySamples); free(samples); }
@end

int run_metal(void *context, Draw draw, const unsigned char *rgba,unsigned w,unsigned h,unsigned rows,
              const unsigned char *reference,unsigned frames,unsigned mode) {
    @autoreleasepool {
        setbuf(stdout,NULL);
        pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE,0);
        Driver *driver=[Driver new];
        if (mode>Fullscreen) return 2;
        driver->mode=mode;
        driver->context=context;
        driver->draw=draw;
        driver->limit=frames+Warmup;
        driver->samples=calloc(driver->limit,sizeof(Sample));
        if (!driver->samples || ![driver prepare:rgba width:w height:h rows:rows]) return 2;
        NSActivityOptions options=NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical;
        if (mode!=Offscreen) options |= NSActivityIdleDisplaySleepDisabled;
        id activity=[NSProcessInfo.processInfo beginActivityWithOptions:options reason:@"Measuring text frame delivery"];
        // All timings run as an AppKit application. The offscreen case
        // exercises the same desktop environment without opening a panel.
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:mode==Fullscreen ? NSApplicationActivationPolicyRegular : NSApplicationActivationPolicyAccessory];
        [NSApp finishLaunching];
        int result = [driver run:reference];
        [NSProcessInfo.processInfo endActivity:activity];
        return result;
    }
}
