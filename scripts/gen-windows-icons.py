"""从源图生成 Windows 用的图标与安装程序图片（结果入库，构建时不运行本脚本）。

    python scripts/gen-windows-icons.py

需要 Pillow（pip install pillow），在 Windows 上运行（字体取自 C:\\Windows\\Fonts）。生成：

- src-tauri/icons/icon.ico：应用与安装程序图标。包含 100%~250% 缩放下任务栏、托盘、资源管理器会用到的全部尺寸，
  最大的放在第一项（Tauri 只用第一项生成其他平台的窗口图标）。缺尺寸时系统会拿相近尺寸缩放，图标发虚。
- src-tauri/icons/installer/sidebar.bmp：安装向导欢迎页、完成页左侧的竖图。
- src-tauri/icons/installer/header.bmp：安装向导其他页面顶部的横幅。

安装向导的图片按 2 倍尺寸生成：NSIS 会把图片缩放到控件的实际像素大小，高分屏上也清晰。BMP 不支持透明，
背景直接画进图里。
"""

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "src-tauri" / "icons"
ILLUSTRATIONS = ROOT / "src" / "assets" / "illustrations"
FONTS = Path("C:/Windows/Fonts")

ACCENT = (229, 64, 106)  # 与界面 --accent 一致
INK = (122, 34, 60)
SOFT_INK = (150, 84, 104)

ICO_SIZES = [256, 128, 96, 80, 72, 64, 56, 48, 40, 36, 32, 28, 24, 20, 16]


def font(name: str, size: int) -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(str(FONTS / name), size)


def write_ico(src: Image.Image, dst: Path) -> None:
    blobs = []
    for s in ICO_SIZES:
        buf = io.BytesIO()
        src.resize((s, s), Image.Resampling.LANCZOS).save(buf, "PNG", optimize=True)
        blobs.append(buf.getvalue())
    out = io.BytesIO()
    out.write(struct.pack("<HHH", 0, 1, len(ICO_SIZES)))
    offset = 6 + 16 * len(ICO_SIZES)
    for s, b in zip(ICO_SIZES, blobs):
        out.write(struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(b), offset))
        offset += len(b)
    for b in blobs:
        out.write(b)
    dst.write_bytes(out.getvalue())


def vertical_gradient(size: tuple[int, int], top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    w, h = size
    img = Image.new("RGB", size)
    px = img.load()
    for y in range(h):
        t = y / (h - 1)
        c = tuple(round(a + (b - a) * t) for a, b in zip(top, bottom))
        for x in range(w):
            px[x, y] = c
    return img


def centered_text(draw: ImageDraw.ImageDraw, width: int, y: int, text: str, fnt, fill) -> None:
    left, _, right, _ = draw.textbbox((0, 0), text, font=fnt)
    draw.text(((width - (right - left)) / 2 - left, y), text, font=fnt, fill=fill)


def sidebar(dst: Path) -> None:
    w, h = 328, 628  # 164x314 的 2 倍
    img = vertical_gradient((w, h), (255, 246, 248), (250, 196, 210)).convert("RGBA")
    mascot = Image.open(ILLUSTRATIONS / "goodbye.webp").convert("RGBA")
    mascot.thumbnail((280, 280), Image.Resampling.LANCZOS)
    img.alpha_composite(mascot, ((w - mascot.width) // 2, 96))
    d = ImageDraw.Draw(img)
    centered_text(d, w, 392, "AniNest", font("segoeuib.ttf", 52), ACCENT)
    centered_text(d, w, 462, "番栖", font("msyhbd.ttc", 34), INK)
    centered_text(d, w, 530, "一键追番，自在观看", font("msyh.ttc", 22), SOFT_INK)
    img.convert("RGB").save(dst, "BMP")


def header(dst: Path, icon: Image.Image) -> None:
    w, h = 300, 114  # 150x57 的 2 倍
    img = Image.new("RGBA", (w, h), (255, 255, 255, 255))
    mark = icon.resize((84, 84), Image.Resampling.LANCZOS)
    img.alpha_composite(mark, (14, (h - 84) // 2))
    d = ImageDraw.Draw(img)
    d.text((112, 22), "AniNest", font=font("segoeuib.ttf", 36), fill=ACCENT)
    d.text((114, 66), "番栖", font=font("msyhbd.ttc", 22), fill=INK)
    img.convert("RGB").save(dst, "BMP")


def main() -> None:
    icon = Image.open(ICONS / "icon.png").convert("RGBA")
    write_ico(icon, ICONS / "icon.ico")
    installer = ICONS / "installer"
    installer.mkdir(exist_ok=True)
    sidebar(installer / "sidebar.bmp")
    header(installer / "header.bmp", icon)
    print("已生成 icon.ico、installer/sidebar.bmp、installer/header.bmp")


if __name__ == "__main__":
    main()
