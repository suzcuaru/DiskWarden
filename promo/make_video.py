"""Промо-ролик DiskWarden (без внешних сервисов): PIL-кадры → ffmpeg (H.264 + AAC),
музыка синтезируется numpy (мягкие пэды Am–F–C–G + whoosh на переходах).
Запуск: python promo/make_video.py [out.mp4]
"""
import io
import math
import os
import subprocess
import sys
import wave

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
SHOTS = os.path.join(HERE, "screenshots")
SCENE = os.path.join(HERE, "scene-laptop.png")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "promo.mp4")
VERSION = open(os.path.join(ROOT, "VERSION"), encoding="utf-8").read().strip()

W, H, FPS = 1920, 1080, 30

F_BOLD = r"C:\Windows\Fonts\segoeuib.ttf"
F_SEMI = r"C:\Windows\Fonts\seguisb.ttf"
F_REG = r"C:\Windows\Fonts\segoeui.ttf"


def font(path, size):
    try:
        return ImageFont.truetype(path, size)
    except Exception:
        return ImageFont.load_default()


# ── слайды ──────────────────────────────────────────────────────────────────
SLIDES = [
    ("overview.png", "Обзор дисков", "реальные тома, SMART, температура и здоровье"),
    ("disk-healthy.png", "Здоровье дисков", "атрибуты SMART и остаток ресурса носителя"),
    ("rules.png", "Правила очистки", "сценарии: мусор, старые файлы, крупные файлы"),
    ("cleanup.png", "Умный поиск мусора", "категории, выбор групп и удаление в один клик"),
    ("indexing.png", "Индексация и поиск", "поиск по содержимому документов + OCR на CPU или GPU"),
    ("heatmap.png", "Карта активности", "когда и что менялось на диске"),
    ("archive.png", "Архивация", "сжатие и ротация старых файлов"),
    ("settings.png", "Настройки", "трей, уведомления, веб-доступ и API"),
]

D = 2.4          # длительность слайда, с
FADE = 0.45      # кроссфейд между слайдами, с
INTRO = 3.2
SCENE_D = 4.2
T_SHOTS0 = INTRO + SCENE_D
OUTRO = 3.4
TOTAL = T_SHOTS0 + D * len(SLIDES) + OUTRO


def fit_cover(im, w, h):
    r = max(w / im.width, h / im.height)
    im2 = im.resize((int(im.width * r + 0.5), int(im.height * r + 0.5)), Image.LANCZOS)
    x = (im2.width - w) // 2
    y = (im2.height - h) // 2
    return im2.crop((x, y, x + w, y + h))


def rounded(im, rad):
    mask = Image.new("L", im.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, im.width - 1, im.height - 1], radius=rad, fill=255)
    out = im.convert("RGBA")
    out.putalpha(mask)
    return out


# статичные «фоны» под слайды (размытый затемнённый кадр)
def bg_for(im):
    b = fit_cover(im, W, H).filter(ImageFilter.GaussianBlur(46))
    a = np.asarray(b.convert("RGB"), dtype=np.float32) * 0.30
    a += np.array([6, 10, 16], dtype=np.float32)
    return Image.fromarray(np.clip(a, 0, 255).astype(np.uint8), "RGB").convert("RGBA")


# виньетка
_yy, _xx = np.mgrid[0:H, 0:W].astype(np.float32)
_vig = np.clip(1.05 - 0.42 * (((_xx - W / 2) / (W * 0.62)) ** 2 + ((_yy - H / 2) / (H * 0.62)) ** 2), 0.35, 1.0)[..., None]
del _yy, _xx


def gradient_bg(glow_xy=(0.5, 0.45), glow_rgb=(20, 130, 125), strength=0.55):
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    y = yy / H
    col = np.zeros((H, W, 3), dtype=np.float32)
    col[..., 0] = 10 * (1 - y) + 4 * y
    col[..., 1] = 14 * (1 - y) + 6 * y
    col[..., 2] = 22 * (1 - y) + 10 * y
    g = np.exp(-(((xx / W - glow_xy[0]) / 0.34) ** 2 + ((yy / H - glow_xy[1]) / 0.36) ** 2))
    for i in range(3):
        col[..., i] += g * glow_rgb[i] * strength
    col *= _vig
    return Image.fromarray(np.clip(col, 0, 255).astype(np.uint8), "RGB").convert("RGBA")


BG_INTRO = gradient_bg((0.5, 0.46), (24, 170, 160), 0.62)
BG_OUTRO = gradient_bg((0.5, 0.5), (20, 130, 125), 0.45)

# сцена
scene_im = Image.open(SCENE).convert("RGB")
scene_cover = fit_cover(scene_im, W, H)

# слайды: подготавливаем фон + «карточку» скриншота
slide_cache = []
for fn, title, sub in SLIDES:
    im = Image.open(os.path.join(SHOTS, fn)).convert("RGB")
    bg = bg_for(im)
    card_w, card_h = 1560, int(1560 * im.height / im.width)
    card = rounded(im.resize((card_w, card_h), Image.LANCZOS), 22)
    # тень под карточкой
    sh = Image.new("RGBA", (card_w + 160, card_h + 160), (0, 0, 0, 0))
    ImageDraw.Draw(sh).rounded_rectangle([80, 80, card_w + 80, card_h + 80], radius=26, fill=(0, 0, 0, 175))
    sh = sh.filter(ImageFilter.GaussianBlur(34))
    slide_cache.append((bg, card, sh, title, sub))

F_TITLE = font(F_BOLD, 132)
F_SUB = font(F_REG, 44)
F_SMALL = font(F_SEMI, 26)
F_CAP = font(F_BOLD, 54)
F_CAPSUB = font(F_REG, 30)
F_OUT1 = font(F_BOLD, 96)
F_OUT2 = font(F_SEMI, 40)


def ease(t):
    t = max(0.0, min(1.0, t))
    return t * t * (3 - 2 * t)


def fade_alpha(t, t_in, dur_in, t_out, dur_out):
    a = 1.0
    if t < t_in + dur_in:
        a = min(a, max(0.0, (t - t_in) / dur_in))
    if t > t_out - dur_out:
        a = min(a, max(0.0, (t_out - t) / dur_out))
    return ease(a)


def text_center(d, txt, f, y, fill, alpha=1.0):
    if alpha <= 0.01:
        return
    c = tuple(list(fill[:3]) + [int(255 * alpha)])
    b = d.textbbox((0, 0), txt, font=f)
    d.text(((W - (b[2] - b[0])) / 2 - b[0], y), txt, font=f, fill=c)


def render_intro(t):
    f = BG_INTRO.copy()
    a = fade_alpha(t, 0.0, 0.7, INTRO, 0.5)
    lay = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d = ImageDraw.Draw(lay)
    # логотип-диск
    cx, cy, r = W // 2, 350, 78
    d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=(64, 214, 198, int(255 * a)), width=7)
    d.ellipse([cx - 26, cy - 26, cx + 26, cy + 26], fill=(64, 214, 198, int(255 * a)))
    d.arc([cx - r + 10, cy - r + 10, cx + r - 10, cy + r - 10], 200, 320, fill=(255, 255, 255, int(170 * a)), width=5)
    text_center(d, "DiskWarden", F_TITLE, 470, (245, 248, 252), a)
    text_center(d, "Менеджер дисков для Windows", F_SUB, 640, (150, 210, 205), a)
    text_center(d, "SMART  ·  очистка мусора  ·  индексация  ·  поиск по документам", F_SMALL, 730, (140, 152, 168), a * 0.95)
    f.alpha_composite(lay)
    return f


def render_scene(t):
    # медленный наезд
    local = max(0.0, min(1.0, t / SCENE_D))
    z = 1.0 + 0.055 * ease(local)
    cw, ch = int(W * z), int(H * z)
    crop = scene_cover.resize((cw, ch), Image.LANCZOS)
    x0 = (cw - W) // 2
    y0 = (ch - H) // 2
    f = crop.crop((x0, y0, x0 + W, y0 + H)).convert("RGBA")
    a = fade_alpha(t, 0.0, 0.35, SCENE_D, 0.35)
    if a < 0.99:
        f = Image.blend(BG_INTRO, f, a)
    return f


def render_slide(i, t):
    bg, card, sh, title, sub = slide_cache[i]
    f = bg.copy()
    local = t / D
    # въезд/выезд карточки: лёгкий масштаб и сдвиг
    enter = ease(min(1.0, t / 0.5))
    leave = ease(min(1.0, (D - t) / 0.4))
    scale = 0.945 + 0.055 * enter
    dy = int((1 - leave) * 26)
    cw = int(card.width * scale)
    chh = int(card.height * scale)
    c2 = card.resize((cw, chh), Image.LANCZOS)
    sh2 = sh.resize((int(sh.width * scale), int(sh.height * scale)), Image.LANCZOS)
    px = (W - cw) // 2
    py = int(H * 0.115) - 40 + dy + int((1 - enter) * -18)
    lay = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    lay.alpha_composite(sh2, (px - 80, py - 80))
    lay.alpha_composite(c2, (px, py))
    d = ImageDraw.Draw(lay)
    # нижняя подпись
    ta = fade_alpha(t, 0.25, 0.35, D, 0.35)
    d.rounded_rectangle([90, H - 168, 126, H - 58], radius=8, fill=(64, 214, 198, int(255 * ta)))
    d.text((156, H - 172), title, font=F_CAP, fill=(245, 248, 252, int(255 * ta)))
    d.text((158, H - 102), sub, font=F_CAPSUB, fill=(158, 170, 186, int(255 * ta)))
    f.alpha_composite(lay)
    return f


def render_outro(t):
    f = BG_OUTRO.copy()
    a = fade_alpha(t, 0.0, 0.6, OUTRO, 0.6)
    lay = Image.new("RGBA", (W, H), (0, 0, 0, 0))
    d = ImageDraw.Draw(lay)
    text_center(d, "DiskWarden", F_OUT1, 300, (245, 248, 252), a)
    text_center(d, "версия " + VERSION + "  ·  Windows 10 / 11  ·  Apache-2.0", F_OUT2, 450, (150, 210, 205), a)
    # «пилюля» с ссылкой
    link = "github.com/suzcuaru/DiskWarden"
    b = d.textbbox((0, 0), link, font=F_OUT2)
    tw = b[2] - b[0]
    d.rounded_rectangle([(W - tw) / 2 - 34, 560, (W + tw) / 2 + 34, 650], radius=45,
                        outline=(64, 214, 198, int(230 * a)), width=3)
    text_center(d, link, F_OUT2, 580, (230, 244, 242), a)
    text_center(d, "SMART  ·  очистка  ·  индексация  ·  архив  ·  веб-доступ и API", F_SMALL, 720, (128, 140, 156), a * 0.9)
    f.alpha_composite(lay)
    return f


def frame_at(t):
    """Кадр (RGB Image) в момент t секунд: сегменты + общий кроссфейд на стыках."""
    segs = [(0.0, INTRO, render_intro)]
    segs.append((INTRO, INTRO + SCENE_D, render_scene))
    for i in range(len(SLIDES)):
        segs.append((T_SHOTS0 + i * D, T_SHOTS0 + (i + 1) * D, lambda lt, i=i: render_slide(i, lt)))
    segs.append((T_SHOTS0 + D * len(SLIDES), TOTAL, render_outro))
    hf = FADE / 2
    for idx, (s, e, fn) in enumerate(segs):
        if s <= t < e:
            if idx > 0 and t - s < hf:
                k = ease((t - s + hf) / FADE)
                a = segs[idx - 1][2](segs[idx - 1][1] - segs[idx - 1][0] - 0.001).convert("RGB")
                b = fn(0.001).convert("RGB")
                return Image.blend(a, b, k)
            if idx + 1 < len(segs) and e - t < hf:
                k = ease((t - (e - hf)) / FADE)
                a = fn(e - s - 0.001).convert("RGB")
                b = segs[idx + 1][2](0.001).convert("RGB")
                return Image.blend(a, b, k)
            return fn(t - s).convert("RGB")
    return render_outro(OUTRO - 0.01).convert("RGB")


# ── музыка ──────────────────────────────────────────────────────────────────
def synthesize_audio(path, dur):
    sr = 44100
    n = int(sr * dur)
    t = np.arange(n, dtype=np.float64) / sr
    out = np.zeros((n, 2), dtype=np.float64)

    def note(freq, start, length, amp=0.16, harm=(1.0, 0.35, 0.18, 0.08), attack=0.5, release=1.4, pan=0.0):
        i0 = int(start * sr)
        i1 = min(n, int((start + length + release) * sr))
        if i0 >= n:
            return
        tt = np.arange(i1 - i0, dtype=np.float64) / sr
        env = np.minimum(1.0, tt / attack) * np.minimum(1.0, np.maximum(0.0, (length + release - tt) / release))
        env = env * env * (3 - 2 * env)
        vib = 1.0 + 0.0035 * np.sin(2 * np.pi * 4.6 * tt)
        sig = np.zeros_like(tt)
        for k, h in enumerate(harm, start=1):
            sig += h * np.sin(2 * np.pi * freq * k * tt * vib + k * 0.7)
        sig *= env * amp
        gl, gr = (1 - pan) / 2 + 0.25, (1 + pan) / 2 + 0.25
        out[i0:i1, 0] += sig * gl / 0.75 * 0.75
        out[i0:i1, 1] += sig * gr / 0.75 * 0.75

    def midi(m):
        return 440.0 * 2 ** ((m - 69) / 12)

    # прогрессия Am – F – C – G (по 2 такта ~ 4.8 с)
    chords = [
        (45, [57, 60, 64, 69]),  # Am
        (41, [53, 57, 60, 65]),  # F
        (48, [55, 60, 64, 67]),  # C
        (43, [55, 59, 62, 67]),  # G
    ]
    bar = dur / 5.25
    for k in range(int(dur / bar) + 1):
        root, tones = chords[k % 4]
        st = k * bar
        note(midi(root), st, bar * 0.96, amp=0.20, attack=0.6, release=1.6)
        for j, m in enumerate(tones):
            note(midi(m), st + j * 0.05, bar * 0.92, amp=0.085, attack=0.8, release=1.8, pan=(-0.35 + 0.23 * j))
        # арпеджио-капли
        for j in range(4):
            note(midi(tones[j] + 12), st + bar * (0.25 + 0.25 * j), 0.35, amp=0.035,
                 harm=(1.0, 0.25), attack=0.02, release=0.6, pan=(-0.5 + 0.33 * j))

    # «whoosh» на переходах между сегментами
    rng = np.random.default_rng(11)
    trans = [INTRO, T_SHOTS0] + [T_SHOTS0 + D * i for i in range(1, len(SLIDES))] + [T_SHOTS0 + D * len(SLIDES)]
    for tt0 in trans:
        i0 = int(max(0, tt0 - 0.35) * sr)
        i1 = min(n, int((tt0 + 0.45) * sr))
        if i1 <= i0:
            continue
        w = rng.normal(0, 1, i1 - i0)
        # полосовой фильтр простым скользящим средним вычитанием
        k = 26
        ker = np.ones(k) / k
        sm = np.convolve(w, ker, mode="same")
        w = w - sm
        tt = np.arange(i1 - i0) / sr
        env = np.sin(np.pi * np.clip(tt / (tt[-1] + 1e-9), 0, 1)) ** 2
        sig = w * env * 0.05
        pan = np.linspace(0.3, -0.3, i1 - i0)
        out[i0:i1, 0] += sig * (0.5 + pan * 0.5)
        out[i0:i1, 1] += sig * (0.5 - pan * 0.5)

    # глобальные fade in/out
    g = np.ones(n)
    fi = int(0.6 * sr); fo = int(1.6 * sr)
    g[:fi] = np.linspace(0, 1, fi) ** 2
    g[-fo:] = np.linspace(1, 0, fo) ** 2
    out *= g[:, None]
    peak = np.max(np.abs(out)) or 1.0
    out = out / peak * 0.86
    pcm = (out * 32767).astype(np.int16)
    with wave.open(path, "wb") as w:
        w.setnchannels(2); w.setsampwidth(2); w.setframerate(sr)
        w.writeframes(pcm.tobytes())


def main():
    wav = os.path.join(os.environ.get("TEMP", HERE), "dw-promo-audio.wav")
    synthesize_audio(wav, TOTAL)
    import imageio_ffmpeg
    ffmpeg = imageio_ffmpeg.get_ffmpeg_exe()
    cmd = [
        ffmpeg, "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS), "-i", "pipe:0",
        "-i", wav, "-c:v", "libx264", "-preset", "medium", "-crf", "18", "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-b:a", "192k", "-shortest", "-movflags", "+faststart", OUT,
    ]
    proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    total_frames = int(TOTAL * FPS)
    for i in range(total_frames):
        t = i / FPS
        proc.stdin.write(frame_at(t).tobytes())
    proc.stdin.close()
    err = proc.stderr.read().decode("utf-8", "replace")
    rc = proc.wait()
    print("ffmpeg rc", rc, "frames", total_frames, "=>", OUT, os.path.getsize(OUT) // 1024, "KB")
    if rc != 0:
        print(err[-1200:])


if __name__ == "__main__":
    main()
