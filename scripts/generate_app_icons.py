#!/usr/bin/env python3
# ==================================================
#  生成符合 Apple 规范的 macOS 应用图标母版（app-icon.png）
#
#  应用图标设计：axiom 现有图标 —— 深蓝底 + 青色同心圆环（靶心），
#  几何与配色按 2026-09 a0210a9 提交的 512px 源图实测：
#    - 背景   rgb(11, 14, 20)
#    - 圆环   rgb(61, 217, 201)，外半径 0.375×边长，环厚 0.0703×边长
#    - 中心点 rgb(61, 217, 201)，半径 0.1406×边长，与圆环同心
#  本脚本按上述参数矢量重绘 1024px 母版（4x 超采样抗锯齿，
#  比直接放大 512 源图边缘更锐利），再套苹果遮罩。
#  注意：resources/icons/person-ai-logo.png 是插画风螃蟹素材图，
#  并非应用图标来源，不要再用它生成图标。
#
#  苹果规范要点（macOS 11 Big Sur 及之后的图标网格）：
#    - 1024x1024 画布，圆角方块（squircle）824x824 居中，
#      四边各留 100px 透明边距（内容占比 80.5%）；
#    - 圆角为苹果「连续曲率」超椭圆（corner radius 185.4），
#      遮罩由 scripts/assets/macos-icon-mask-1024.png 提供——
#      该资产用 macOS CoreAnimation 的 cornerCurve=.continuous
#      一次性渲染并入库，保证曲线与系统图标完全一致；
#    - 图标内不烘焙投影（Dock 由系统自绘阴影）；
#    - icns 需含 16/32/128/256/512 及全部 @2x（含 1024）图层。
#
#  用法（仓库根目录执行）：
#    python3 scripts/generate_app_icons.py                # 默认：重绘 axiom 靶心图标
#    python3 scripts/generate_app_icons.py --source X.png # 或者：对任意满幅/卡片图做圆角
#
#  产出：仓库根目录 app-icon.png（tauri icon 约定的母版文件名）。
#  随后重建整套图标（PNG/icns/ico，含 Windows/Linux；会额外生成
#  ios/ android/ Square* 等本项目用不到的文件，可删除）：
#    cargo tauri icon app-icon.png
#    # 或： node front/node_modules/@tauri-apps/cli/tauri.js icon app-icon.png
# ==================================================
from __future__ import annotations

import argparse
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageDraw

REPO_ROOT = Path(__file__).resolve().parent.parent

CANVAS = 1024          # 母版画布
SHAPE = 824            # 苹果规范圆角方块边长（内容占比 80.5%）
MARGIN = (CANVAS - SHAPE) // 2   # 100
SS = 4                 # 矢量重绘超采样倍数

# axiom 靶心图标设计参数（实测自 a0210a9 的 512px 源图，比例相对画布边长）
TARGET_BG = (11, 14, 20, 255)      # 深蓝底
TARGET_FG = (61, 217, 201, 255)    # 青色
RING_OUTER = 0.375                 # 外环外半径
RING_THICK = 0.0703                # 环厚
DOT_RADIUS = 0.1406                # 中心点半径


def draw_axiom_target(size: int) -> Image.Image:
    """满幅正方形绘制 axiom 靶心图标（深蓝底 + 青色圆环 + 中心点）。"""
    s = size * SS
    im = Image.new("RGBA", (s, s), TARGET_BG)
    d = ImageDraw.Draw(im)
    c = s / 2
    r_outer = RING_OUTER * s
    r_inner = (RING_OUTER - RING_THICK) * s
    r_dot = DOT_RADIUS * s
    d.ellipse([c - r_outer, c - r_outer, c + r_outer, c + r_outer], fill=TARGET_FG)
    d.ellipse([c - r_inner, c - r_inner, c + r_inner, c + r_inner], fill=TARGET_BG)
    d.ellipse([c - r_dot, c - r_dot, c + r_dot, c + r_dot], fill=TARGET_FG)
    return im.resize((size, size), Image.LANCZOS)


def apply_apple_mask(art: Image.Image, mask: Image.Image) -> Image.Image:
    """将满幅画布内容裁成苹果 squircle 形状（alpha 求交集）。"""
    if art.size != (CANVAS, CANVAS):
        art = art.resize((CANVAS, CANVAS), Image.LANCZOS)
    art.putalpha(ImageChops.multiply(art.getchannel("A"), mask))
    validate(art, mask)
    return art


def solid_square_crop(src: Image.Image, threshold: int) -> Image.Image:
    """（--source 模式）提取实心内容（alpha>=threshold）并居中裁成最大正方形。"""
    alpha = np.array(src.getchannel("A"))
    ys, xs = np.where(alpha >= threshold)
    if len(xs) == 0:
        sys.exit(f"[ERROR] 源图没有任何 alpha>={threshold} 的像素: {src}")
    x0, x1 = int(xs.min()), int(xs.max())
    y0, y1 = int(ys.min()), int(ys.max())
    w, h = x1 - x0 + 1, y1 - y0 + 1
    side = min(w, h)
    left = (x0 + x1) // 2 - side // 2
    top = (y0 + y1) // 2 - side // 2
    print(f"    实心区域 bbox=({x0},{y0},{x1},{y1}) 尺寸 {w}x{h} -> 裁方 {side}x{side}")
    return src.crop((left, top, left + side, top + side))


def validate(master: Image.Image, mask: Image.Image) -> None:
    a = np.array(master.getchannel("A"))
    m = np.array(mask)

    bbox = Image.fromarray(a).getbbox()
    expected = (MARGIN, MARGIN, MARGIN + SHAPE, MARGIN + SHAPE)
    if bbox != expected:
        sys.exit(f"[ERROR] 成品边界框 {bbox} != 苹果规范 {expected}（内容未盖满遮罩？请增大 overscan）")

    # 真正的孔洞 = 视觉可见的透明（alpha<200）；249 之类为 8 位量化抖动，忽略
    holes = int(((m >= 250) & (a < 200)).sum())
    if holes > 0:
        sys.exit(f"[ERROR] 遮罩实心区域内有 {holes} 个可见透明像素（四角露缝），请增大 overscan")

    print(f"    校验通过：bbox={bbox}，遮罩区域内无透明像素")


def main() -> None:
    ap = argparse.ArgumentParser(description="生成 Apple 规范的 macOS 应用图标母版")
    ap.add_argument("--mode", choices=["target", "source"], default="target",
                    help="target=矢量重绘 axiom 靶心图标（默认）；source=对 --source 图做圆角")
    ap.add_argument("--source", default=None,
                    help="source 模式的输入图（满幅方形或卡片式设计）")
    ap.add_argument("--mask", default=str(REPO_ROOT / "scripts/assets/macos-icon-mask-1024.png"),
                    help="苹果连续曲率 squircle 遮罩（1024 画布，824 形状居中）")
    ap.add_argument("--output", default=str(REPO_ROOT / "app-icon.png"),
                    help="输出母版路径（默认仓库根 app-icon.png）")
    ap.add_argument("--overscan", type=int, default=10,
                    help="source 模式：内容过扫描像素（默认 10，防四角/边缘露缝）")
    ap.add_argument("--threshold", type=int, default=250,
                    help="source 模式：判定实心内容的 alpha 阈值（排除烘焙阴影）")
    args = ap.parse_args()

    mask = Image.open(args.mask).convert("L")
    if mask.size != (CANVAS, CANVAS):
        sys.exit(f"[ERROR] 遮罩尺寸应为 {CANVAS}x{CANVAS}，实际 {mask.size}: {args.mask}")

    print("==> 生成 macOS 图标母版（Apple 规范：1024 画布 / 824 squircle / 连续曲率圆角）")
    if args.mode == "target":
        print("    模式：矢量重绘 axiom 靶心图标（深蓝底 + 青色同心圆环）")
        master = apply_apple_mask(draw_axiom_target(CANVAS), mask)
    else:
        if not args.source:
            sys.exit("[ERROR] --mode source 需要 --source 指定输入图")
        src = Image.open(args.source).convert("RGBA")
        card = solid_square_crop(src, args.threshold)
        target = SHAPE + args.overscan
        card = card.resize((target, target), Image.LANCZOS)
        print(f"    卡片放大到 {target}x{target}（过扫描 {args.overscan}px）")
        offset = MARGIN - args.overscan // 2
        canvas = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
        canvas.paste(card, (offset, offset), card)
        master = apply_apple_mask(canvas, mask)

    master.save(args.output, optimize=True)
    print(f"==> 已写出 {args.output}")
    print("==> 下一步重建整套图标：cargo tauri icon app-icon.png")


if __name__ == "__main__":
    main()
