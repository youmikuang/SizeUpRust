#!/usr/bin/env python3
"""生成 DMG 安装窗口背景图（需要 Pillow）。

输出：
  assets/dmg/background.png     660x400
  assets/dmg/background@2x.png  1320x800（Retina）

图标位置与 .github/workflows/release.yml 中 appdmg 的布局保持一致：
  应用图标 (180, 200)、Applications (480, 200)，图标大小 96。

用法：python3 scripts/gen_dmg_background.py
"""

import os

from PIL import Image, ImageDraw, ImageFont

W, H = 660, 400
SCALE = 2
OUT_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "dmg")

TITLE = "SizeUpRust"
SUBTITLE_ZH = "将 SizeUpRust 拖入 Applications 完成安装"
SUBTITLE_EN = "Drag SizeUpRust into Applications to install"

TOP = (247, 248, 250)
BOTTOM = (232, 236, 242)
TEXT_PRIMARY = (29, 29, 31)
TEXT_SECONDARY = (110, 110, 115)
TEXT_TERTIARY = (134, 134, 139)
ARROW = (176, 180, 187)


def font(size, bold=False):
    # Hiragino Sans GB: 字面 0 = W3 常规，字面 2 = W6 粗体
    path = "/System/Library/Fonts/Hiragino Sans GB.ttc"
    index = 2 if bold else 0
    return ImageFont.truetype(path, size * SCALE, index=index)


def arrow(draw, start, end, bend, color, width):
    """从 start 到 end 的二次曲线箭头，bend 为中间控制点相对弦的抬高量。"""
    s = SCALE
    x0, y0 = start
    x1, y1 = end
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2 - bend

    def point(t):
        u = 1 - t
        return (u * u * x0 + 2 * u * t * cx + t * t * x1, u * u * y0 + 2 * u * t * cy + t * t * y1)

    pts = [point(i / 60) for i in range(61)]
    draw.line([(x * s, y * s) for x, y in pts], fill=color, width=width * s, joint="curve")

    # 箭头头部：沿曲线末端方向
    px, py = point(1.0)
    qx, qy = point(0.92)
    dx, dy = px - qx, py - qy
    length = (dx * dx + dy * dy) ** 0.5
    dx, dy = dx / length, dy / length
    head = 16
    half = 9
    bx, by = px - dx * head, py - dy * head
    nx, ny = -dy, dx
    draw.polygon(
        [
            (px * s, py * s),
            ((bx + nx * half) * s, (by + ny * half) * s),
            ((bx - nx * half) * s, (by - ny * half) * s),
        ],
        fill=color,
    )


def main():
    img = Image.new("RGB", (W * SCALE, H * SCALE))
    px = img.load()
    for y in range(H * SCALE):
        t = y / (H * SCALE - 1)
        row = tuple(round(TOP[i] * (1 - t) + BOTTOM[i] * t) for i in range(3))
        for x in range(W * SCALE):
            px[x, y] = row

    draw = ImageDraw.Draw(img)
    draw.text((48 * SCALE, 30 * SCALE), TITLE, font=font(30, bold=True), fill=TEXT_PRIMARY)
    draw.text((49 * SCALE, 84 * SCALE), SUBTITLE_ZH, font=font(14), fill=TEXT_SECONDARY)
    draw.text((49 * SCALE, 106 * SCALE), SUBTITLE_EN, font=font(12), fill=TEXT_TERTIARY)
    arrow(draw, (256, 204), (404, 196), 34, ARROW, 3)

    os.makedirs(OUT_DIR, exist_ok=True)
    img.save(os.path.join(OUT_DIR, "background@2x.png"), optimize=True)
    img.resize((W, H), Image.LANCZOS).save(os.path.join(OUT_DIR, "background.png"), optimize=True)


if __name__ == "__main__":
    main()
