// AniNest 插帧：VapourSynth 插件 rifeml，用 CoreML 运行 RIFE v4.6（macOS / Apple 芯片）。
//
// rifeml.RIFE(clip clip, data model[, int sc=1, int units=0])
//   clip：RGBS（32 位浮点平面 RGB），尺寸固定
//   model：编译好的 .mlmodelc 目录（scripts/vfi-macos/convert_rife_coreml.py 生成、coremlcompiler 编译）
//   sc：1 = 读取输入帧的 _SceneChangeNext，切镜处的中间帧直接复制前一帧
//   units：0 = CPU+GPU（默认，实测最快），1 = CPU+神经网络引擎，2 = 全部
// 输出帧数与帧率都是输入的 2 倍：第 2i 帧是原始第 i 帧，第 2i+1 帧是 i 与 i+1 之间的中间帧，和 Windows 版
// rife.RIFE(factor_num=2) 的排列一致，interp.vpy 两端共用。
//
// 模型输入 img0 / img1（fp16，[1,3,H,W]）、grid（fp16，[1,2,H,W]，归一化采样网格）、fdiv（fp16，[1,2,1,1]，
// ((W-1)/2, (H-1)/2)），输出 out（fp16，[1,3,H,W]）。模型只接受枚举的几档尺寸（见 kSizesH / kSizesW，须与转换脚本
// 一致），帧尺寸补边（复制边缘像素）到能装下它的最小一档，推理后裁回。
#import <Accelerate/Accelerate.h>
#import <CoreML/CoreML.h>
#import <Foundation/Foundation.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>

#include "VapourSynth4.h"
#include "VSHelper4.h"

static const int kSizesH[] = {384, 544, 736, 1088};
static const int kSizesW[] = {512, 736, 960, 1280, 1440, 1920};

typedef struct {
    VSNode *node;
    VSVideoInfo vi;
    int srcFrames;
    int sc;
    int w, h;   // 帧尺寸
    int pw, ph; // 补边后的模型尺寸
    void *model; // MLModel（CFBridgingRetain）
    void *grid;  // MLMultiArray
    void *fdiv;  // MLMultiArray
    pthread_mutex_t lock;
} RifeData;

static int pickSize(const int *sizes, int n, int need) {
    for (int i = 0; i < n; i++)
        if (sizes[i] >= need) return sizes[i];
    return 0;
}

static MLMultiArray *newHalfArray(NSArray<NSNumber *> *shape, NSError **err) {
    return [[MLMultiArray alloc] initWithShape:shape dataType:MLMultiArrayDataTypeFloat16 error:err];
}

// RGBS 帧 → fp16 [1,3,ph,pw]，右侧和下方复制边缘像素
static void packFrame(const VSFrame *f, const VSAPI *vsapi, const RifeData *d, uint16_t *dst) {
    for (int p = 0; p < 3; p++) {
        const uint8_t *src = vsapi->getReadPtr(f, p);
        ptrdiff_t stride = vsapi->getStride(f, p);
        uint16_t *plane = dst + (size_t)p * d->ph * d->pw;
        for (int y = 0; y < d->ph; y++) {
            const float *row = (const float *)(src + (y < d->h ? y : d->h - 1) * stride);
            uint16_t *out = plane + (size_t)y * d->pw;
            vImage_Buffer s = {.data = (void *)row, .height = 1, .width = (vImagePixelCount)d->w, .rowBytes = (size_t)d->w * 4};
            vImage_Buffer t = {.data = out, .height = 1, .width = (vImagePixelCount)d->w, .rowBytes = (size_t)d->w * 2};
            vImageConvert_PlanarFtoPlanar16F(&s, &t, kvImageNoFlags);
            for (int x = d->w; x < d->pw; x++) out[x] = out[d->w - 1];
        }
    }
}

static const VSFrame *VS_CC rifeGetFrame(int n, int activationReason, void *instanceData, void **frameData, VSFrameContext *frameCtx,
                                         VSCore *core, const VSAPI *vsapi) {
    (void)frameData;
    RifeData *d = (RifeData *)instanceData;
    int i = n / 2;
    int j = i + 1 < d->srcFrames ? i + 1 : i;
    if (activationReason == arInitial) {
        vsapi->requestFrameFilter(i, d->node, frameCtx);
        if (n % 2 && j != i) vsapi->requestFrameFilter(j, d->node, frameCtx);
        return NULL;
    }
    if (activationReason != arAllFramesReady) return NULL;

    const VSFrame *a = vsapi->getFrameFilter(i, d->node, frameCtx);
    if (n % 2 == 0 || j == i) return a;
    if (d->sc) {
        int err = 0;
        if (vsapi->mapGetInt(vsapi->getFramePropertiesRO(a), "_SceneChangeNext", 0, &err) && !err) return a;
    }
    const VSFrame *b = vsapi->getFrameFilter(j, d->node, frameCtx);

    @autoreleasepool {
        NSError *e = nil;
        NSArray<NSNumber *> *shape = @[ @1, @3, @(d->ph), @(d->pw) ];
        MLMultiArray *in0 = newHalfArray(shape, &e), *in1 = in0 ? newHalfArray(shape, &e) : nil;
        if (!in1) {
            vsapi->freeFrame(a);
            vsapi->freeFrame(b);
            vsapi->setFilterError([NSString stringWithFormat:@"rifeml: 分配输入失败：%@", e].UTF8String, frameCtx);
            return NULL;
        }
        // 转换在锁外做，多帧并行准备；推理在锁内串行（GPU 只有一个）
        packFrame(a, vsapi, d, (uint16_t *)in0.dataPointer);
        packFrame(b, vsapi, d, (uint16_t *)in1.dataPointer);
        vsapi->freeFrame(b);

        NSDictionary *feed = @{
            @"img0" : [MLFeatureValue featureValueWithMultiArray:in0],
            @"img1" : [MLFeatureValue featureValueWithMultiArray:in1],
            @"grid" : [MLFeatureValue featureValueWithMultiArray:(__bridge MLMultiArray *)d->grid],
            @"fdiv" : [MLFeatureValue featureValueWithMultiArray:(__bridge MLMultiArray *)d->fdiv],
        };
        MLDictionaryFeatureProvider *provider = [[MLDictionaryFeatureProvider alloc] initWithDictionary:feed error:&e];
        id<MLFeatureProvider> result = nil;
        if (provider) {
            pthread_mutex_lock(&d->lock);
            result = [(__bridge MLModel *)d->model predictionFromFeatures:provider error:&e];
            pthread_mutex_unlock(&d->lock);
        }
        MLMultiArray *out = [result featureValueForName:@"out"].multiArrayValue;
        if (!out || out.dataType != MLMultiArrayDataTypeFloat16 || out.shape.count != 4) {
            vsapi->freeFrame(a);
            vsapi->setFilterError([NSString stringWithFormat:@"rifeml: 推理失败：%@", e ?: @"输出格式不符"].UTF8String, frameCtx);
            return NULL;
        }
        VSFrame *dst = vsapi->newVideoFrame(&d->vi.format, d->w, d->h, a, core);
        vsapi->freeFrame(a);
        const ptrdiff_t cs = out.strides[1].integerValue, rs = out.strides[2].integerValue;
        __block BOOL ok = YES;
        [out getBytesWithHandler:^(const void *bytes, NSInteger size) {
          (void)size;
          const uint16_t *base = (const uint16_t *)bytes;
          for (int p = 0; p < 3; p++) {
              uint8_t *wp = vsapi->getWritePtr(dst, p);
              ptrdiff_t stride = vsapi->getStride(dst, p);
              for (int y = 0; y < d->h; y++) {
                  vImage_Buffer s = {.data = (void *)(base + p * cs + y * rs), .height = 1, .width = (vImagePixelCount)d->w,
                                     .rowBytes = (size_t)d->w * 2};
                  vImage_Buffer t = {.data = wp + y * stride, .height = 1, .width = (vImagePixelCount)d->w, .rowBytes = (size_t)d->w * 4};
                  if (vImageConvert_Planar16FtoPlanarF(&s, &t, kvImageNoFlags) != kvImageNoError) ok = NO;
              }
          }
        }];
        if (!ok) {
            vsapi->freeFrame(dst);
            vsapi->setFilterError("rifeml: 输出转换失败", frameCtx);
            return NULL;
        }
        return dst;
    }
}

static void VS_CC rifeFree(void *instanceData, VSCore *core, const VSAPI *vsapi) {
    (void)core;
    RifeData *d = (RifeData *)instanceData;
    vsapi->freeNode(d->node);
    if (d->model) CFRelease(d->model);
    if (d->grid) CFRelease(d->grid);
    if (d->fdiv) CFRelease(d->fdiv);
    pthread_mutex_destroy(&d->lock);
    free(d);
}

static void VS_CC rifeCreate(const VSMap *in, VSMap *out, void *userData, VSCore *core, const VSAPI *vsapi) {
    (void)userData;
    int err = 0;
    VSNode *node = vsapi->mapGetNode(in, "clip", 0, NULL);
    const VSVideoInfo *vi = vsapi->getVideoInfo(node);
    if (vi->format.colorFamily != cfRGB || vi->format.sampleType != stFloat || vi->format.bitsPerSample != 32 || !vi->width ||
        !vi->height || vi->numFrames < 1) {
        vsapi->freeNode(node);
        vsapi->mapSetError(out, "rifeml: 只接受固定尺寸的 RGBS 片段");
        return;
    }
    int ph = pickSize(kSizesH, (int)(sizeof kSizesH / sizeof *kSizesH), (vi->height + 31) / 32 * 32);
    int pw = pickSize(kSizesW, (int)(sizeof kSizesW / sizeof *kSizesW), (vi->width + 31) / 32 * 32);
    if (!ph || !pw) {
        vsapi->freeNode(node);
        vsapi->mapSetError(out, [NSString stringWithFormat:@"rifeml: 尺寸 %dx%d 超出模型支持范围（最大 1920x1088），请降低处理高度",
                                                           vi->width, vi->height].UTF8String);
        return;
    }
    int sc = vsapi->mapGetIntSaturated(in, "sc", 0, &err);
    if (err) sc = 1;
    int units = vsapi->mapGetIntSaturated(in, "units", 0, &err);
    if (err) units = 0;
    const char *path = vsapi->mapGetData(in, "model", 0, NULL);

    @autoreleasepool {
        NSError *e = nil;
        MLModelConfiguration *cfg = [[MLModelConfiguration alloc] init];
        cfg.computeUnits = units == 1 ? MLComputeUnitsCPUAndNeuralEngine : units == 2 ? MLComputeUnitsAll : MLComputeUnitsCPUAndGPU;
        MLModel *model = [MLModel modelWithContentsOfURL:[NSURL fileURLWithPath:@(path)] configuration:cfg error:&e];
        NSArray<NSNumber *> *gshape = @[ @1, @2, @(ph), @(pw) ];
        MLMultiArray *grid = model ? newHalfArray(gshape, &e) : nil;
        MLMultiArray *fdiv = grid ? newHalfArray(@[ @1, @2, @1, @1 ], &e) : nil;
        if (!fdiv) {
            vsapi->freeNode(node);
            vsapi->mapSetError(out, [NSString stringWithFormat:@"rifeml: 加载模型失败：%@", e].UTF8String);
            return;
        }
        // 采样网格与 PyTorch 的 linspace(-1, 1) 一致（align_corners=True），按补边后的尺寸计算
        float *row = malloc(sizeof(float) * (pw > ph ? pw : ph));
        uint16_t *g = (uint16_t *)grid.dataPointer;
        for (int c = 0; c < 2; c++) {
            int len = c == 0 ? pw : ph;
            for (int k = 0; k < len; k++) row[k] = len > 1 ? -1.0f + 2.0f * k / (len - 1) : 0.0f;
            for (int y = 0; y < ph; y++) {
                uint16_t *dst = g + (size_t)c * ph * pw + (size_t)y * pw;
                if (c == 0) {
                    vImage_Buffer s = {.data = row, .height = 1, .width = (vImagePixelCount)pw, .rowBytes = (size_t)pw * 4};
                    vImage_Buffer t = {.data = dst, .height = 1, .width = (vImagePixelCount)pw, .rowBytes = (size_t)pw * 2};
                    vImageConvert_PlanarFtoPlanar16F(&s, &t, kvImageNoFlags);
                } else {
                    float v = row[y];
                    vImage_Buffer s = {.data = &v, .height = 1, .width = 1, .rowBytes = 4};
                    uint16_t hv;
                    vImage_Buffer t = {.data = &hv, .height = 1, .width = 1, .rowBytes = 2};
                    vImageConvert_PlanarFtoPlanar16F(&s, &t, kvImageNoFlags);
                    for (int x = 0; x < pw; x++) dst[x] = hv;
                }
            }
        }
        free(row);
        float fd[2] = {(pw - 1) / 2.0f, (ph - 1) / 2.0f};
        vImage_Buffer s = {.data = fd, .height = 1, .width = 2, .rowBytes = 8};
        vImage_Buffer t = {.data = fdiv.dataPointer, .height = 1, .width = 2, .rowBytes = 4};
        vImageConvert_PlanarFtoPlanar16F(&s, &t, kvImageNoFlags);

        RifeData *d = calloc(1, sizeof(RifeData));
        d->node = node;
        d->vi = *vi;
        d->srcFrames = vi->numFrames;
        d->vi.numFrames = vi->numFrames > INT_MAX / 2 ? INT_MAX : vi->numFrames * 2;
        if (d->vi.fpsNum > 0 && d->vi.fpsDen > 0) vsh_muldivRational(&d->vi.fpsNum, &d->vi.fpsDen, 2, 1);
        d->sc = sc;
        d->w = vi->width;
        d->h = vi->height;
        d->pw = pw;
        d->ph = ph;
        d->model = (void *)CFBridgingRetain(model);
        d->grid = (void *)CFBridgingRetain(grid);
        d->fdiv = (void *)CFBridgingRetain(fdiv);
        pthread_mutex_init(&d->lock, NULL);
        VSFilterDependency deps[] = {{node, rpGeneral}};
        vsapi->createVideoFilter(out, "RIFE", &d->vi, rifeGetFrame, rifeFree, fmParallel, deps, 1, d, core);
    }
}

VS_EXTERNAL_API(void) VapourSynthPluginInit2(VSPlugin *plugin, const VSPLUGINAPI *vspapi) {
    vspapi->configPlugin("com.aninest.rifeml", "rifeml", "RIFE v4.6 frame interpolation via CoreML", VS_MAKE_VERSION(1, 0),
                         VAPOURSYNTH_API_VERSION, 0, plugin);
    vspapi->registerFunction("RIFE", "clip:vnode;model:data;sc:int:opt;units:int:opt;", "clip:vnode;", rifeCreate, NULL, plugin);
}
