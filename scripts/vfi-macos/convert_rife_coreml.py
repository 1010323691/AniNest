"""把 RIFE v4.6 权重转成 CoreML 模型（.mlpackage），供 rifeml 插件使用。由 scripts/build-vfi-runtime-macos.sh 调用。

用法：python convert_rife_coreml.py <flownet_v4.6.pkl> <输出 .mlpackage>

- 输入输出都是 fp16；timestep 固定 0.5（2× 插帧）；warp 的采样网格 grid 与归一化系数 fdiv 作为输入，由插件按尺寸算好传入。
- 尺寸用枚举（SIZES_H × SIZES_W，须与 rifeml.m 的 kSizesH / kSizesW 一致）：实测可变尺寸（RangeDim）比固定尺寸慢约 45%，
  枚举尺寸与固定尺寸一样快。插件把帧补边到能装下它的最小一档。
- 可变尺寸下 coremltools 不支持按小数倍数缩小的双线性缩放，这里改成按输出尺寸缩放；输入已补齐到 32 的倍数，两种写法结果一致。
"""
import os
import sys
import types

import numpy as np
import torch
import torch.nn as nn
import torch.nn.functional as F

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ifnet_v4_6 as ifm  # noqa: E402

SIZES_H = (384, 544, 736, 1088)
SIZES_W = (512, 736, 960, 1280, 1440, 1920)


def warp(img, flow, fdiv, grid):
    # fdiv：[1,2,1,1] = ((W-1)/2, (H-1)/2)；grid：linspace(-1, 1) 网格（align_corners=True）
    g = (grid + flow / fdiv).permute(0, 2, 3, 1)
    return F.grid_sample(img, g, mode='bilinear', padding_mode='border', align_corners=True)


def interpolate(x, scale_factor=None, mode='bilinear', **_):
    return F.interpolate(x, scale_factor=scale_factor, mode=mode, recompute_scale_factor=True)


ifm.warp = warp
ifm.F = types.SimpleNamespace(interpolate=interpolate)


class Rife2x(nn.Module):
    def __init__(self, net):
        super().__init__()
        self.net = net

    def forward(self, img0, img1, grid, fdiv):
        ts = img0[:, :1] * 0.0 + 0.5
        return self.net(img0, img1, ts, fdiv, grid)


def grid_for(h, w):
    gx = torch.linspace(-1.0, 1.0, w).view(1, 1, 1, w).expand(1, 1, h, w)
    gy = torch.linspace(-1.0, 1.0, h).view(1, 1, h, 1).expand(1, 1, h, w)
    return torch.cat([gx, gy], 1), torch.tensor([(w - 1) / 2.0, (h - 1) / 2.0]).view(1, 2, 1, 1)


def main(pkl, out):
    import coremltools as ct

    net = ifm.IFNet(scale=1, ensemble=False)
    sd = torch.load(pkl, map_location='cpu', weights_only=False)
    net.load_state_dict({k.replace('module.', ''): v for k, v in sd.items()}, strict=True)
    model = Rife2x(net.eval()).eval()

    h, w = 736, 1280
    grid, fdiv = grid_for(h, w)
    example = (torch.rand(1, 3, h, w), torch.rand(1, 3, h, w), grid, fdiv)
    with torch.no_grad():
        traced = torch.jit.trace(model, example)

    shapes = [(hh, ww) for hh in SIZES_H for ww in SIZES_W]

    def enum(c):
        return ct.EnumeratedShapes(shapes=[(1, c, hh, ww) for hh, ww in shapes], default=(1, c, h, w))

    ml = ct.convert(
        traced,
        inputs=[ct.TensorType(name='img0', shape=enum(3), dtype=np.float16),
                ct.TensorType(name='img1', shape=enum(3), dtype=np.float16),
                ct.TensorType(name='grid', shape=enum(2), dtype=np.float16),
                ct.TensorType(name='fdiv', shape=(1, 2, 1, 1), dtype=np.float16)],
        outputs=[ct.TensorType(name='out', dtype=np.float16)],
        compute_precision=ct.precision.FLOAT16,
        minimum_deployment_target=ct.target.macOS15,
    )
    ml.short_description = 'RIFE v4.6 (hzwer/Practical-RIFE, MIT) 2x frame interpolation for AniNest'
    ml.save(out)

    # 自检：平滑图案平移几个像素的一对帧，与 PyTorch fp32 比较（随机噪声的光流本身混乱，不适合做对照）
    yy, xx = torch.meshgrid(torch.arange(h, dtype=torch.float32), torch.arange(w, dtype=torch.float32), indexing='ij')

    def pattern(dx):
        x = xx - dx
        return torch.stack([0.5 + 0.4 * torch.sin(x / 23.0) * torch.cos(yy / 31.0), 0.5 + 0.4 * torch.sin((x + yy) / 41.0),
                            0.5 + 0.4 * torch.cos(x / 17.0)])[None]

    a, b = pattern(0.0), pattern(6.0)
    with torch.no_grad():
        ref = model(a, b, grid, fdiv).numpy()
    got = ml.predict({'img0': a.numpy().astype(np.float16), 'img1': b.numpy().astype(np.float16),
                      'grid': grid.numpy().astype(np.float16), 'fdiv': fdiv.numpy().astype(np.float16)})['out']
    mean_err = float(np.abs(got.astype(np.float32) - ref).mean())
    print(f'已保存 {out}；与 PyTorch fp32 的平均误差 {mean_err:.4f}')
    if mean_err > 0.005:
        sys.exit('转换结果误差过大')


if __name__ == '__main__':
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
