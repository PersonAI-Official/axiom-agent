"""生成 axiom-agent 占位图标：深底 #0B0E14 + 青蓝 #3DD9C9 圆环与中心点。
仅用 stdlib（zlib/struct）手写 PNG 编码；icon.ico 采用 PNG-in-ICO 容器封装 256 图。
"""
import os
import struct
import zlib

BG = (11, 14, 20)       # #0B0E14
ACCENT = (61, 217, 201)  # #3DD9C9

OUT_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "icons")


def make_png(size: int) -> bytes:
    w = h = size
    cx = cy = (size - 1) / 2.0
    ring_r = size * 0.34
    ring_w = max(size * 0.07, 1.5)
    dot_r = size * 0.14
    rows = []
    for y in range(h):
        row = bytearray()
        row.append(0)  # filter type 0
        for x in range(w):
            d = ((x - cx) ** 2 + (y - cy) ** 2) ** 0.5
            if abs(d - ring_r) <= ring_w / 2 or d <= dot_r:
                px = ACCENT
            else:
                px = BG
            row += bytes(px)
        rows.append(bytes(row))
    raw = b"".join(rows)

    def chunk(tag: bytes, data: bytes) -> bytes:
        c = tag + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    return png


def make_ico(png256: bytes) -> bytes:
    # ICO 头 + 1 个目录项（宽高 0 表示 256），PNG-in-ICO
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack("<BBBBHHII", 0, 0, 0, 0, 1, 32, len(png256), 6 + 16)
    return header + entry + png256


def main() -> None:
    os.makedirs(OUT_DIR, exist_ok=True)
    png256 = make_png(256)
    for name, size in [
        ("32x32.png", 32),
        ("64x64.png", 64),
        ("128x128.png", 128),
        ("128x128@2x.png", 256),
        ("256x256.png", 256),
        ("512x512.png", 512),
    ]:
        data = make_png(size) if size != 256 else png256
        with open(os.path.join(OUT_DIR, name), "wb") as f:
            f.write(data)
        print(f"wrote {name} ({len(data)} bytes)")
    with open(os.path.join(OUT_DIR, "icon.ico"), "wb") as f:
        f.write(make_ico(png256))
    print("wrote icon.ico")


if __name__ == "__main__":
    main()
