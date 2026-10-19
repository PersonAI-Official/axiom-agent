#!/usr/bin/env python3
# ==================================================
#  生成符合 Apple 规范的 macOS 应用图标母版（app-icon.png）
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
#  流程：
#    1. 从源图（resources/icons/person-ai-logo.png）提取实心卡片
#       （alpha>=250），居中裁方；
#    2. 放大到 824+overscan（默认 834，约 1.2% 过扫描，
#       保证画面完全盖住遮罩圆角、四角不露透明缝隙）；
#    3. 与遮罩求交集 alpha，合成 1024x1024 母版；
#    4. 校验遮罩实心区域内无透明像素、边界框精确为 (100,100,924,924)。
#
#  用法（仓库根目录执行）：
#    python3 scripts/generate_app_icons.py
#
#  产出：仓库根目录 app-icon.png（tauri icon 约定的母版文件名）。
#  随后重建整套图标（PNG/icns/ico，含 Windows/Linux）：
#    cargo tauri icon app-icon.png
#    # 或： node front/node_modules/@tauri-apps/cli/tauri.js icon app-icon.png
# ==================================================
from __future__ import annotations

import argparse
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops

REPO_ROOT = Path(__file__).resolve().parent.parent

CANVAS = 1024          # 母版画布
SHAPE = 824            # 苹果规范圆角方块边长（内容占比 80.5%）
MARGIN = (CANVAS - SHAPE) // 2   # 100


def solid_square_crop(src: Image.Image, threshold: int) -> Image.Image:
    """提取实心内容（alpha>=threshold）并居中裁成最大正方形。"""
    alpha = np.array(src.getchannel("A"))
    ys, xs = np.where(alpha >= threshold)
    if len(xs) == 0:
        sys.exit(f"[ERROR] 源图没有任何 alpha>={threshold} 的像素: {src}")
    x0, x1 = int(xs.min()), int(xs.max())
    y0, y1 = int(ys.min()), int(ys.max())
    w, h = x1 - x0 + 1, y1 - y0 + 1
    side = min(w, h)
    cx, cy = (x0 + x1) // 2, (y0 + y1) // 2
    left = cx - side // 2
    top = cy - side // 2
    print(f"    实心区域 bbox=({x0},{y0},{x1},{y1}) 尺寸 {w}x{h} -> 裁方 {side}x{side}")
    return src.crop((left, top, left + side, top + side))


def build_master(source: Path, mask_path: Path, overscan: int, threshold: int) -> Image.Image:
    src = Image.open(source).convert("RGBA")
    mask = Image.open(mask_path).convert("L")
    if mask.size != (CANVAS, CANVAS):
        sys.exit(f"[ERROR] 遮罩尺寸应为 {CANVAS}x{CANVAS}，实际 {mask.size}: {mask_path}")

    card = solid_square_crop(src, threshold)
    target = SHAPE + overscan
    card = card.resize((target, target), Image.LANCZOS)
    print(f"    卡片放大到 {target}x{target}（过扫描 {overscan}px，约 {overscan / SHAPE:.2%}）")

    # 居中粘贴：遮罩形状位于 (100,100)-(924,924)，卡片中心与其对齐
    offset = MARGIN - overscan // 2
    master = Image.new("RGBA", (CANVAS, CANVAS), (0, 0, 0, 0))
    master.paste(card, (offset, offset), card)

    # 与苹果遮罩求交集 alpha：最终形状完全由遮罩决定
    master.putalpha(ImageChops.multiply(master.getchannel("A"), mask))

    validate(master, mask)
    return master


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
    ap.add_argument("--source", default=str(REPO_ROOT / "resources/icons/person-ai-logo.png"),
                    help="源图（含卡片式主体设计）")
    ap.add_argument("--mask", default=str(REPO_ROOT / "scripts/assets/macos-icon-mask-1024.png"),
                    help="苹果连续曲率 squircle 遮罩（1024 画布，824 形状居中）")
    ap.add_argument("--output", default=str(REPO_ROOT / "app-icon.png"),
                    help="输出母版路径（默认仓库根 app-icon.png）")
    ap.add_argument("--overscan", type=int, default=10,
                    help="内容过扫描像素（默认 10，防止四角露缝）")
    ap.add_argument("--threshold", type=int, default=250,
                    help="判定实心内容的 alpha 阈值（默认 250，排除烘焙阴影）")
    args = ap.parse_args()

    print("==> 生成 macOS 图标母版（Apple 规范：1024 画布 / 824 squircle / 连续曲率圆角）")
    master = build_master(Path(args.source), Path(args.mask), args.overscan, args.threshold)
    master.save(args.output, optimize=True)
    print(f"==> 已写出 {args.output}")
    print("==> 下一步重建整套图标：cargo tauri icon app-icon.png")


if __name__ == "__main__":
    main()
