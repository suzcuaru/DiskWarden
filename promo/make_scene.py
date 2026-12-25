"""Сцена для промо: ноутбук на тёмном столе с экраном = overview.png (собирается без внешних сервисов).
Запуск: python promo/make_scene.py [promo/screenshots/overview.png] [promo/scene-laptop.png]
"""
import os
import sys
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageEnhance

HERE = os.path.dirname(os.path.abspath(__file__))
SRC = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "screenshots", "overview.png")
OUT = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, "scene-laptop.png")

W, H = 2560, 1440
rng = np.random.default_rng(7)


def lerp(a, b, t):
    return a + (b - a) * t


# ── фон: тёмная студия, вертикальный градиент + виньетка + шум ───────────────
y = np.linspace(0, 1, H)[:, None]
x = np.linspace(0, 1, W)[None, :]
top = np.array([10, 14, 22], dtype=np.float32)
bot = np.array([4, 6, 10], dtype=np.float32)
bg = top[None, None, :] * (1 - y[..., None]) + bot[None, None, :] * y[..., None]
bg = np.broadcast_to(bg, (H, W, 3)).copy()
# тёплый ключ сверху справа, холодный блик слева
glow_r = np.exp(-(((x - 0.86) / 0.30) ** 2 + ((y - 0.10) / 0.34) ** 2))
bg += glow_r[..., None] * np.array([42, 26, 14], dtype=np.float32)
glow_l = np.exp(-(((x - 0.10) / 0.28) ** 2 + ((y - 0.55) / 0.40) ** 2))
bg += glow_l[..., None] * np.array([6, 28, 34], dtype=np.float32)
# виньетка
vig = np.clip(1.08 - 0.55 * (((x - 0.5) / 0.62) ** 2 + ((y - 0.52) / 0.62) ** 2), 0.25, 1.0)
bg *= vig[..., None]
# шум
bg += rng.normal(0, 2.2, (H, W, 1)).astype(np.float32)
base = Image.fromarray(np.clip(bg, 0, 255).astype(np.uint8), "RGB").convert("RGBA")

# ── боке на заднем плане ────────────────────────────────────────────────────
bokeh = Image.new("RGBA", (W, H), (0, 0, 0, 0))
bd = ImageDraw.Draw(bokeh)
pal = [(255, 176, 92), (86, 220, 210), (255, 214, 150), (60, 170, 210), (255, 130, 84)]
for i in range(34):
    bx = rng.uniform(0.02, 0.98) * W
    by = rng.uniform(0.03, 0.56) * H
    r = rng.uniform(10, 46)
    c = pal[i % len(pal)]
    a = int(rng.uniform(26, 88))
    bd.ellipse([bx - r, by - r, bx + r, by + r], fill=c + (a,))
bokeh = bokeh.filter(ImageFilter.GaussianBlur(7))
base.alpha_composite(bokeh)

# ── геометрия ноутбука (дизайн 1920×1080, масштабируем на W×H) ───────────────
S = W / 1920.0
def pt(px, py):
    return (px * S, py * S)

# внешний контур крышки (лёгкая перспектива)
bezel = [pt(518, 118), pt(1402, 118), pt(1382, 706), pt(538, 706)]
# внутренняя область экрана
scr = [pt(544, 142), pt(1376, 142), pt(1356, 676), pt(564, 676)]
# основание (клавиатурная палуба): трапеция вниз
deck_top_l, deck_top_r = pt(538, 706), pt(1382, 706)
deck_bot_r, deck_bot_l = pt(1668, 872), pt(252, 872)

# ── свечение за ноутбуком ───────────────────────────────────────────────────
glow = Image.new("RGBA", (W, H), (0, 0, 0, 0))
gd = ImageDraw.Draw(glow)
gd.polygon([(bezel[0][0] - 70, bezel[0][1] + 20), (bezel[1][0] + 70, bezel[1][1] + 20),
            (bezel[2][0] + 110, bezel[2][1] + 40), (bezel[3][0] - 110, bezel[3][1] + 40)],
           fill=(40, 200, 185, 120))
glow = glow.filter(ImageFilter.GaussianBlur(90))
base.alpha_composite(glow)

# ── отражение экрана на столе (мягкий блик под ноутбуком) ───────────────────
refl = Image.new("RGBA", (W, H), (0, 0, 0, 0))
rd = ImageDraw.Draw(refl)
rd.polygon([deck_bot_l, deck_bot_r, (deck_bot_r[0] + 220, deck_bot_r[1] + 230),
            (deck_bot_l[0] - 220, deck_bot_l[1] + 230)], fill=(30, 150, 150, 46))
refl = refl.filter(ImageFilter.GaussianBlur(48))
base.alpha_composite(refl)

# ── крышка: корпус с рамкой ─────────────────────────────────────────────────
lid = Image.new("RGBA", (W, H), (0, 0, 0, 0))
ld = ImageDraw.Draw(lid)
ld.polygon(bezel, fill=(17, 19, 24, 255))
# тонкий светлый кант по верхней кромке
ld.line([bezel[0], bezel[1]], fill=(120, 132, 150, 180), width=max(2, int(3 * S)))
ld.line([bezel[0], bezel[3]], fill=(72, 82, 98, 140), width=max(2, int(3 * S)))
ld.line([bezel[1], bezel[2]], fill=(72, 82, 98, 140), width=max(2, int(3 * S)))
# логотип-точка на нижней рамке
cx = (bezel[3][0] + bezel[2][0]) / 2
cy = (bezel[3][1] + bezel[2][1]) / 2 + 16 * S
ld.ellipse([cx - 5 * S, cy - 5 * S, cx + 5 * S, cy + 5 * S], fill=(60, 200, 185, 220))
base.alpha_composite(lid)

# ── перспективная проекция скриншота на экран ───────────────────────────────
img = Image.open(SRC).convert("RGB")
img = ImageEnhance.Sharpness(img).enhance(1.15)
iw, ih = img.size


def persp_coeffs(dst, src):
    """Коэффициенты PIL PERSPECTIVE: выход (x,y) → вход (u,v)."""
    A, B = [], []
    for (X, Y), (u, v) in zip(dst, src):
        A.append([X, Y, 1, 0, 0, 0, -u * X, -u * Y]); B.append(u)
        A.append([0, 0, 0, X, Y, 1, -v * X, -v * Y]); B.append(v)
    c = np.linalg.solve(np.array(A, dtype=np.float64), np.array(B, dtype=np.float64))
    return c.tolist()


src_pts = [(0, 0), (iw, 0), (iw, ih), (0, ih)]
coeffs = persp_coeffs(scr, src_pts)
warped = img.transform((W, H), Image.PERSPECTIVE, coeffs, Image.BICUBIC)

# маска экрана (полигон с чуть скруглёнными углами)
mask = Image.new("L", (W, H), 0)
ImageDraw.Draw(mask).polygon(scr, fill=255)
mask = mask.filter(ImageFilter.GaussianBlur(0.8))
base.paste(warped, (0, 0), mask)

# блик-стекло по диагонали
sheen = Image.new("RGBA", (W, H), (0, 0, 0, 0))
sd = ImageDraw.Draw(sheen)
x0, y0 = scr[0]
x1, y1 = scr[2]
sd.polygon([(x0, y0), (x0 + (x1 - x0) * 0.42, y0), (x0 + (x1 - x0) * 0.12, y1), (x0, y1)],
           fill=(255, 255, 255, 20))
sd.polygon([(x0 + (x1 - x0) * 0.55, y0), (x0 + (x1 - x0) * 0.62, y0), (x0 + (x1 - x0) * 0.32, y1),
            (x0 + (x1 - x0) * 0.25, y1)], fill=(255, 255, 255, 12))
sheen.putalpha(Image.composite(sheen.getchannel("A"), Image.new("L", (W, H), 0), mask))
base.alpha_composite(sheen)

# ── клавиатурная палуба ─────────────────────────────────────────────────────
deck = Image.new("RGBA", (W, H), (0, 0, 0, 0))
dd = ImageDraw.Draw(deck)
deck_poly = [deck_top_l, deck_top_r, deck_bot_r, deck_bot_l]
dd.polygon(deck_poly, fill=(26, 28, 34, 255))
# верхняя грань-шарнир
dd.line([deck_top_l, deck_top_r], fill=(86, 96, 112, 255), width=max(2, int(3 * S)))
# клавиши: ряды в перспективе (билинейное сужение)
rows, cols = 6, 14
top_y, bot_y = 730, 828
for r in range(rows + 1):
    ty = top_y + (bot_y - top_y) * r / rows
    f = (ty - 706) / (872 - 706)
    xl = lerp(ot_l := (632), 420, f)
    xr = lerp(1288, 1500, f)
    xl, xr = xl * S, xr * S
    yy = ty * S
    if r % 1 == 0:
        dd.line([(xl, yy), (xr, yy)], fill=(52, 56, 66, 255), width=max(1, int(2 * S)))
for c in range(cols + 1):
    f = c / cols
    # края клавиатурной зоны
    p_tl = (lerp(632, 1288, 0) * S, top_y * S)
    x_tl, y_tl = 632 * S, top_y * S
    x_tr, y_tr = 1288 * S, top_y * S
    x_bl, y_bl = 420 * S, bot_y * S
    x_br, y_br = 1500 * S, bot_y * S
    xt = lerp(x_tl, x_tr, f); yt = y_tl
    xb = lerp(x_bl, x_br, f); yb = y_bl
    dd.line([(xt, yt), (xb, yb)], fill=(52, 56, 66, 255), width=max(1, int(2 * S)))
# тачпад
tp = [(lerp(840, 1060, 0) * S, 842 * S), (1060 * S, 842 * S), (1090 * S, 862 * S), (812 * S, 862 * S)]
dd.polygon(tp, outline=(70, 76, 88, 255))
# подсветка клавиш — лёгкое бирюзовое свечение
kg = Image.new("RGBA", (W, H), (0, 0, 0, 0))
kgd = ImageDraw.Draw(kg)
kgd.polygon([(660 * S, 730 * S), (1260 * S, 730 * S), (1460 * S, 828 * S), (460 * S, 828 * S)],
            fill=(40, 200, 185, 26))
kg = kg.filter(ImageFilter.GaussianBlur(26))
# маскируем свечение областью палубы
kmask = Image.new("L", (W, H), 0)
ImageDraw.Draw(kmask).polygon(deck_poly, fill=255)
kg.putalpha(Image.composite(kg.getchannel("A"), Image.new("L", (W, H), 0), kmask))
base.alpha_composite(kg)
base.alpha_composite(deck)
# тонкая светлая кромка переднего края палубы
front = Image.new("RGBA", (W, H), (0, 0, 0, 0))
fd = ImageDraw.Draw(front)
fd.line([deck_bot_l, deck_bot_r], fill=(150, 160, 178, 230), width=max(2, int(4 * S)))
fd.polygon([deck_bot_l, deck_bot_r, (deck_bot_r[0] + 10 * S, deck_bot_r[1] + 14 * S),
            (deck_bot_l[0] - 10 * S, deck_bot_l[1] + 14 * S)], fill=(12, 13, 16, 255))
base.alpha_composite(front)

# ── финальный грейд + вывод ─────────────────────────────────────────────────
out = np.asarray(base.convert("RGB"), dtype=np.float32)
# лёгкое затемнение низа
yy = np.linspace(0, 1, H)[:, None, None]
out = out * (1 - 0.25 * np.clip((yy - 0.78) / 0.22, 0, 1))
out += rng.normal(0, 1.2, out.shape).astype(np.float32)
Image.fromarray(np.clip(out, 0, 255).astype(np.uint8), "RGB").save(OUT, optimize=True)
print("saved", OUT, os.path.getsize(OUT) // 1024, "KB")
