# AniNest 2× 实时插帧：VapourSynth + RIFE，可选中间帧后处理（C+）。Windows 用 RIFE ncnn Vulkan（方案 C），
# macOS 用 rifeml 插件（CoreML 运行同一个 RIFE v4.6 模型），两个插件输出的帧排列相同。
# 由 mpv 的 --vf=vapoursynth=file=<本文件> 加载；运行环境（Python + VapourSynth + RIFE 插件与模型）在用户首次开启时下载，
# 应用通过环境变量 VSSCRIPT_PATH 指向它的 VSScript 库。路线选型与 Mac 端实测见 docs/dev/design/video-interpolation.md，
# Windows 方案对比与实测数据见 PR #48 的说明。
#
# 参数（环境变量，由应用按设置传入）：
#   VFI_C_HEIGHT     RIFE 处理高度上限，默认 720；0 = 始终按原分辨率。片源更高时只在这个高度生成中间帧再放大，原始帧保持原画
#   VFI_C_STATIC_PIX 静止像素保留 "lo,hi,radius,feather[,guard,contrast[,cwin[,strict]]]"（8 bit 单位），0 = 关闭
#   VFI_C_DETAIL     低运动区细节补偿 "lo,hi,gain"（仅降分辨率处理时生效），0 = 关闭
#   VFI_C_PLUGINS    插件目录（macOS 由应用传入；Windows 不传，按运行环境的固定布局推算）
#   VFI_C_MODEL / VFI_C_GPU_THREAD / VFI_C_STATIC / VFI_C_SC / VFI_C_GPU_ID / VFI_C_KERNEL / VFI_C_UNITS：调试用，默认值即实测选定值
import os
import sys
from fractions import Fraction

import vapoursynth as vs

core = vs.core
# VapourSynth 默认帧缓存上限约为物理内存的一半，播放用不着；压到 1 GiB
core.max_cache_size = 1024
G = globals()

MAC = sys.platform == 'darwin'
RUNTIME = os.path.abspath(os.path.join(os.path.dirname(vs.__file__), '..', '..', '..'))
PLUGINS = os.environ.get('VFI_C_PLUGINS') or os.path.join(RUNTIME, 'vs-plugins')
# rifeml（macOS）的 CoreML 模型只接受到 1920×1088 的尺寸，更大的片源先缩到这个范围内再插
MAC_MAX = (1920, 1080)
# 片源已经是高帧率（如 50/60 fps）时不再翻倍：收益小、负载翻倍
MAX_SOURCE_FPS = 35


def log(msg):
    print(f'[aninest-vfi] {msg}', file=sys.stderr, flush=True)


def opt(env, default, conv=str):
    v = os.environ.get(env, '')
    if v == '':
        return default
    try:
        return conv(v)
    except (TypeError, ValueError):
        log(f'{env}={v!r} 无效，用默认值 {default!r}')
        return default


MODEL = opt('VFI_C_MODEL', 'rife-v4.6.mlmodelc' if MAC else 'rife-v4.6_ensembleFalse')
PROC_H = opt('VFI_C_HEIGHT', 720, int)
GPU_THREAD = opt('VFI_C_GPU_THREAD', 4, int)
STATIC_TH = opt('VFI_C_STATIC', 0.001, float)
SC_TH = opt('VFI_C_SC', 0.1, float)
GPU_ID = opt('VFI_C_GPU_ID', -1, int)
KERNEL = opt('VFI_C_KERNEL', 'bicubic').lower()
if KERNEL not in ('bicubic', 'spline36', 'lanczos', 'bilinear'):
    KERNEL = 'bicubic'
STATIC_PIX = opt('VFI_C_STATIC_PIX', '0')
DETAIL = opt('VFI_C_DETAIL', '0')
UNITS = opt('VFI_C_UNITS', 0, int)  # rifeml：0 = CPU+GPU，1 = CPU+神经网络引擎，2 = 全部

for ns, lib in ((('rifeml', 'librifeml.dylib'),) if MAC else (('rife', 'librife.dll'), ('misc', 'MiscFilters.dll'))):
    if not hasattr(core, ns):
        core.std.LoadPlugin(os.path.join(PLUGINS, lib))


def scene_change(clip, th):
    """标记切镜：_SceneChangeNext = 与下一帧的亮度差（0～1）超过 th。有 misc.SCDetect（Windows 运行环境）就用它，
    否则（macOS 运行环境没有 MiscFilters）用 PlaneStats 算同样的差值。"""
    if hasattr(core, 'misc'):
        return core.misc.SCDetect(clip, threshold=th)
    diff = core.std.PlaneStats(clip, clip[1:] + clip[-1:], plane=0)

    def mark(n, f):
        out = f[0].copy()
        out.props['_SceneChangeNext'] = int(f[1].props['PlaneStatsDiff'] > th)
        return out

    return core.std.ModifyFrame(clip, [clip, diff], mark)


def fps_fraction(fps):
    """container_fps（浮点）→ 有理数；NTSC 系列还原成 x000/1001。异常返回 None。"""
    try:
        fps = float(fps)
    except (TypeError, ValueError):
        return None
    if not (fps == fps) or fps < 1 or fps > 240:
        return None
    ntsc = fps * 1.001
    if abs(ntsc - round(ntsc)) < 0.005 and abs(fps - round(fps)) > 0.005:
        return Fraction(int(round(ntsc)) * 1000, 1001)
    if abs(fps - round(fps)) < 0.0005:
        return Fraction(int(round(fps)), 1)
    return Fraction(fps).limit_denominator(1001)


def parse_nums(text, n):
    """'2,6,2,2' → [2.0, 6.0, 2.0, 2.0]；'0'/''/'off' → None（关闭）。n 可以是允许的个数元组。"""
    text = str(text).strip().lower()
    if text in ('', '0', 'off', 'none'):
        return None
    v = [float(x) for x in text.split(',')]
    if len(v) not in (n if isinstance(n, tuple) else (n,)):
        raise ValueError(f'需要 {n} 个数，收到 {text!r}')
    return v


def enhance_mid(mid, prev, nxt, small=None, kernel='bicubic', static=None, detail=None):
    """中间帧后处理。mid：RIFE 中间帧（已回到原尺寸、原格式）；prev / nxt：对应的原始前、后帧。

    static：|prev-next| 亮度差取邻域最大值后，≤ lo 的像素权重 1、≥ hi 权重 0、中间线性过渡，再羽化；按权重把
        RIFE 结果换成原分辨率的 (prev+next)/2，硬字幕、台标、静止背景走这条路。guard > 0 时只保留「离运动区够远」或
        「高对比静止结构」的像素，防止细物体穿过时被抹掉；strict > 0 时极高对比结构（白字黑边）另按逐像素判定。
    detail：只在降分辨率处理时生效，把降分辨率丢掉的高频按低运动权重乘 gain 加回亮度。
    """
    fmt = mid.format
    if fmt.sample_type != vs.INTEGER or fmt.color_family != vs.YUV or (static is None and (detail is None or small is None)):
        return mid
    bits = fmt.bits_per_sample
    sc = 1 << (bits - 8)
    peak = (1 << bits) - 1
    W, H = mid.width, mid.height

    def gray(c):
        return core.std.ShufflePlanes(c, 0, vs.GRAY)

    avg = core.std.Merge(prev, nxt, 0.5)
    py, ny = gray(prev), gray(nxt)
    d = core.std.Expr([py, ny], 'x y - abs')
    radius = int(static[2]) if static else 1
    feather = int(static[3]) if static else 1
    for _ in range(radius):
        d = core.std.Maximum(d)

    def weight(lo, hi):
        lo, hi = lo * sc, max(hi, lo + 0.5) * sc
        w = core.std.Expr(d, f'{hi} x - {peak} * {hi - lo} / 0 max {peak} min')
        if feather > 0:
            w = core.std.BoxBlur(w, hradius=feather, vradius=feather)
        return w

    out = mid
    if detail is not None and small is not None:
        ay = gray(avg)
        resizer = getattr(core.resize, 'Spline36' if kernel == 'spline36' else kernel.capitalize())
        low = resizer(core.resize.Bicubic(ay, width=small[0], height=small[1]), width=W, height=H)
        wd = weight(detail[0], detail[1])
        my = core.std.Expr([gray(out), ay, low, wd], f'x y z - {detail[2]} * a * {peak} / +')
        out = core.std.ShufflePlanes([my, out], [0, 1, 2], vs.YUV)
    if static is not None:
        ws = weight(static[0], static[1])
        if len(static) >= 6 and static[4] > 0:
            far = d
            for _ in range(max(int(static[4]) - radius, 0)):
                far = core.std.Maximum(far)
            ay = gray(avg)
            mx = mn = ay
            for _ in range(int(static[6]) if len(static) >= 7 else 2):
                mx, mn = core.std.Maximum(mx), core.std.Minimum(mn)
            lo, hi, c = static[0] * sc, max(static[1], static[0] + 0.5) * sc, static[5] * sc
            gd = core.std.Expr([far, mx, mn], f'{hi} x - {peak} * {hi - lo} / y z - {c / 2} - {peak} * {c / 2} / max '
                                              f'0 max {peak} min')
            if feather > 0:
                gd = core.std.BoxBlur(gd, hradius=feather, vradius=feather)
            ws = core.std.Expr([ws, gd], f'x y * {peak} /')
            if len(static) >= 8 and static[7] > 0:
                d0 = core.std.Expr([py, ny], 'x y - abs')
                cs = static[7] * sc
                w0 = core.std.Expr([d0, mx, mn], f'{hi} x - {peak} * {hi - lo} / y z - {cs / 2} - {peak} * {cs / 2} / '
                                                  f'0 max {peak} min min 0 max')
                ws = core.std.Expr([ws, w0], 'x y max')
        sw, sh = fmt.subsampling_w, fmt.subsampling_h
        if sw or sh:
            wc = core.resize.Bilinear(ws, width=W >> sw, height=H >> sh)
            mask = core.std.ShufflePlanes([ws, wc, wc], [0, 0, 0], vs.YUV)
        else:
            mask = core.std.ShufflePlanes([ws, ws, ws], [0, 0, 0], vs.YUV)
        out = core.std.MaskedMerge(out, avg, mask)
    return out


# 时间戳：mpv 按每个输出帧的 _DurationNum/_DurationDen 累加，不看片段帧率。容器没写帧率时（部分 mkv）container_fps 为 0，
# 脚本加载时也读不到真实帧时长（mpv 此时给的是占位帧），所以最后按原始帧的实际时长重写输出帧时长（各占一半），
# 帧率只用于日志和片段信息；高帧率片源在帧率未知时逐帧判断，不调用 RIFE。
raw = G['video_in']
known = fps_fraction(G.get('container_fps'))
fps = known or Fraction(24000, 1001)
if known is None:
    log(f'container_fps={G.get("container_fps")!r}：帧率未知，按实际帧时长输出，高于 {MAX_SOURCE_FPS} fps 的帧不插')
src = core.std.AssumeFPS(raw, fpsnum=fps.numerator, fpsden=fps.denominator)
W, H = src.width, src.height
fmt = src.format


def frame_seconds(f):
    num, den = f.props.get('_DurationNum', 0), f.props.get('_DurationDen', 0)
    return num / den if num > 0 and den > 0 else 0.0


if (known is not None and known > MAX_SOURCE_FPS) or fmt.color_family != vs.YUV:
    log(f'{W}x{H} {fmt.name} {float(fps):.3f} fps：不插帧，原样输出')
    raw.set_output()
else:
    # 颜色属性：mpv 交给 VapourSynth 的帧不带 _Matrix，缺失时 720p 及以上按 709、以下按 601
    DEFAULT_MATRIX = 1 if H >= 720 else 6
    KNOWN_MATRIX = {1: '709', 5: '470bg', 6: '170m', 9: '2020ncl'}
    RANGES = (int(vs.RANGE_FULL), int(vs.RANGE_LIMITED))

    def fix_props(n, f):
        m = f.props.get('_Matrix', 2)
        r = f.props.get('_Range', None)
        r = int(r) if r is not None else None
        if m in KNOWN_MATRIX and r in RANGES:
            return f
        out = f.copy()
        if m not in KNOWN_MATRIX:
            out.props['_Matrix'] = DEFAULT_MATRIX
        if r not in RANGES:
            out.props['_Range'] = int(vs.RANGE_LIMITED)
        return out

    yuv = core.std.ModifyFrame(src, src, fix_props)
    # 切镜检测：属性随 resize 带到 RGB，RIFE sc=True 读取后在切镜处复制前一帧
    if SC_TH > 0:
        yuv = scene_change(yuv, SC_TH)

    if PROC_H and PROC_H < H:
        ph = PROC_H - PROC_H % 2
        pw = int(round(W * ph / H / 2)) * 2
    else:
        pw, ph = W, H
    if MAC and (pw > MAC_MAX[0] or ph > MAC_MAX[1]):
        k = min(MAC_MAX[0] / pw, MAC_MAX[1] / ph)
        pw, ph = int(pw * k / 2) * 2, int(ph * k / 2) * 2
    rgb = core.resize.Bicubic(yuv, width=pw, height=ph, format=vs.RGBS)

    if MAC:
        doubled = core.rifeml.RIFE(rgb, model=os.path.join(PLUGINS, 'models', MODEL), sc=int(SC_TH > 0), units=UNITS)
    else:
        rife_args = dict(model_path=os.path.join(PLUGINS, 'models', MODEL), factor_num=2, factor_den=1,
                         gpu_thread=GPU_THREAD, uhd=False, sc=SC_TH > 0, tta=False)
        if GPU_ID >= 0:
            rife_args['gpu_id'] = GPU_ID
        doubled = core.rife.RIFE(rgb, **rife_args)
    mid = core.std.SelectEvery(doubled, cycle=2, offsets=1)  # 第 2i+1 帧 = i 与 i+1 之间

    try:
        STATIC_CFG = parse_nums(STATIC_PIX, (4, 6, 7, 8))
    except ValueError as e:
        log(f'VFI_C_STATIC_PIX 无效（{e}），关闭')
        STATIC_CFG = None
    try:
        DETAIL_CFG = parse_nums(DETAIL, 3)
    except ValueError as e:
        log(f'VFI_C_DETAIL 无效（{e}），关闭')
        DETAIL_CFG = None
    SMALL = (pw, ph) if (pw, ph) != (W, H) else None
    resize_back = getattr(core.resize, 'Spline36' if KERNEL == 'spline36' else KERNEL.capitalize())
    nxt_src = src[1:] + src[-1:]  # 第 i 帧 = 原始第 i+1 帧，与 mid 的第 i 帧对齐
    back = {}

    def back_node(matrix, rng):
        key = (matrix, rng)
        if key not in back:
            b = resize_back(mid, width=W, height=H, format=fmt.id, matrix_s=KNOWN_MATRIX[matrix],
                            range_s='full' if rng == int(vs.RANGE_FULL) else 'limited')
            back[key] = enhance_mid(b, src, nxt_src, small=SMALL, kernel=KERNEL, static=STATIC_CFG, detail=DETAIL_CFG)
        return back[key]

    # 重复画格（番剧一拍二、一拍三）：中间帧直接用原始帧，RIFE 那一帧不会被请求，省约一半 GPU
    still = core.std.PlaneStats(yuv, yuv[1:] + yuv[-1:], plane=0) if STATIC_TH > 0 else yuv

    def pick_back(n, f):
        if STATIC_TH > 0 and f[1].props['PlaneStatsDiff'] < STATIC_TH:
            return src
        # 帧率未知时逐帧判断：高帧率片源（如 60 fps 录屏）中间帧直接用原始帧
        if known is None and 0 < frame_seconds(f[2]) < 1 / MAX_SOURCE_FPS:
            return src
        return back_node(f[0].props['_Matrix'], int(f[0].props['_Range']))

    mid_yuv = core.std.FrameEval(back_node(DEFAULT_MATRIX, int(vs.RANGE_LIMITED)), pick_back, prop_src=[yuv, still, raw])
    out = core.std.Interleave([src, mid_yuv])  # 原始帧不经过 RGB 往返，直接与中间帧交错
    out = core.std.AssumeFPS(out, fpsnum=(fps * 2).numerator, fpsden=(fps * 2).denominator)

    # 输出第 n 帧的时长 = 原始第 n//2 帧实际时长的一半
    raw2 = core.std.Interleave([raw, raw], modify_duration=False)

    def half_duration(n, f):
        o = f[0].copy()
        num, den = f[1].props.get('_DurationNum', 0), f[1].props.get('_DurationDen', 0)
        if num > 0 and den > 0:
            o.props['_DurationNum'] = num
            o.props['_DurationDen'] = den * 2
        return o

    out = core.std.ModifyFrame(out, [out, raw2], half_duration)
    log(f'{W}x{H} {fmt.name} {float(fps):.3f} → {float(out.fps):.3f} fps；proc={pw}x{ph} '
        f'static_pix={STATIC_CFG} detail={DETAIL_CFG if SMALL else "n/a"}')
    out.set_output()
