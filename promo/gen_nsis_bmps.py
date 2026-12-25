# -*- coding: utf-8 -*-
# Генерация BMP для NSIS-установщика DiskWarden (Tauri nsis headerImage/sidebarImage).
# Дизайн: плоские цвета, крупный текст, без градиентов (мыло/пиксели при скейле).
# Запуск: python promo/gen_nsis_bmps.py  → installer/assets/nsis-sidebar.bmp + nsis-header.bmp
from PIL import Image, ImageDraw, ImageFont
import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ASSETS = os.path.join(ROOT, 'installer', 'assets')
ICON = os.path.join(ROOT, 'src-tauri', 'icons', 'icon.ico')
S = 8  # суперсэмплинг
OUT_SCALE = 3  # битмапы пишутся в 3x разрешении: NSIS MUI2 растягивает на контрол
               # (FitControl), даунскейл с 3x даёт чёткий текст на DPI 100/150/200%

BG      = (244, 246, 245)   # --background
PRIMARY = (0, 153, 102)     # --primary зелёный
DARK    = (16, 22, 19)      # почти --foreground
GREY    = (96, 108, 102)
MIST    = (222, 240, 231)

def fonts():
    win = os.environ.get('WINDIR', r'C:\Windows') + os.sep + 'Fonts'
    def pick(names, size):
        for n in names:
            p = os.path.join(win, n)
            if os.path.exists(p):
                return ImageFont.truetype(p, size)
        return ImageFont.load_default(size)
    return {
        'name': pick(['segoeuib.ttf', 'arialbd.ttf'], 26 * S),
        'tag':  pick(['segoeui.ttf', 'arial.ttf'], 13 * S),
        'hdr':  pick(['segoeuib.ttf', 'arialbd.ttf'], 17 * S),
    }

def load_icon(size_px):
    ico = Image.open(ICON)
    sizes = sorted(ico.ico.sizes(), reverse=True) if hasattr(ico, 'ico') else []
    ico.size = max(sizes) if sizes else (256, 256)
    im = ico.convert('RGBA')
    return im.resize((size_px * S, size_px * S), Image.LANCZOS)

def center_text(d, cx, y, text, font, fill):
    w = d.textlength(text, font=font)
    d.text((cx - w / 2, y), text, font=font, fill=fill)

def gen_sidebar():
    W, H = 164 * S, 314 * S
    im = Image.new('RGB', (W, H), BG)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, 12 * S - 1, H], fill=PRIMARY)          # плоская полоса
    d.rectangle([12 * S, 0, 13 * S - 1, H], fill=(0, 103, 61))  # тёмный край
    d.ellipse([20 * S, 30 * S, 164 * S, 174 * S], fill=MIST)     # круг-подложка
    d.ellipse([40 * S, 50 * S, 144 * S, 154 * S], fill=BG)       # кольцо
    icn = load_icon(88)
    im.paste(icn, ((W - icn.width) // 2, 56 * S), icn)
    F = fonts()
    center_text(d, W / 2, 196 * S, 'DiskWarden', F['name'], DARK)
    center_text(d, W / 2, 238 * S, 'менеджер дисков', F['tag'], GREY)
    return im.resize((164 * OUT_SCALE, 314 * OUT_SCALE), Image.LANCZOS)

def gen_header():
    W, H = 150 * S, 57 * S
    im = Image.new('RGB', (W, H), BG)
    d = ImageDraw.Draw(im)
    d.rectangle([0, H - 4 * S, W, H], fill=PRIMARY)           # полоса снизу
    icn = load_icon(34)
    im.paste(icn, (10 * S, (H - icn.height) // 2), icn)
    F = fonts()
    f = F['hdr']
    y = (H - (f.size + 6)) // 2
    d.text((54 * S, y), 'DiskWarden', font=f, fill=DARK)
    return im.resize((150 * OUT_SCALE, 57 * OUT_SCALE), Image.LANCZOS)

# ── Тёмные BMP для OCR-установщика (welcome.bmp 164×312, header.bmp 150×57) ──
DBG_BG  = (8, 8, 10)        # 0x08080A — как MUI_BGCOLOR в DiskWardenOcrPack.nsi
DBG_FG  = (237, 239, 240)   # EDEDF0 — MUI_TEXTCOLOR
DBG_MUT = (148, 158, 154)   # приглушённый серо-зелёный

def gen_dark_fonts():
    win = os.environ.get('WINDIR', r'C:\Windows') + os.sep + 'Fonts'
    def pick(names, size):
        for n in names:
            p = os.path.join(win, n)
            if os.path.exists(p):
                return ImageFont.truetype(p, size)
        return ImageFont.load_default(size)
    return {
        'name': pick(['segoeuib.ttf', 'arialbd.ttf'], 20 * S),
        'tag':  pick(['segoeui.ttf', 'arial.ttf'], 12 * S),
        'hdr':  pick(['segoeuib.ttf', 'arialbd.ttf'], 13 * S),
    }

def gen_welcome():
    W, H = 164 * S, 312 * S
    im = Image.new('RGB', (W, H), DBG_BG)
    d = ImageDraw.Draw(im)
    F = gen_dark_fonts()
    icn = load_icon(72)                                        # иконка приложения
    im.paste(icn, ((W - icn.width) // 2, 56 * S), icn)
    center_text(d, W / 2, 186 * S, 'DiskWarden', F['name'], DBG_FG)
    center_text(d, W / 2, 224 * S, 'менеджер дисков', F['tag'], DBG_MUT)
    # короткая зелёная полоса под подписью
    bw, bh = 40 * S, 4 * S
    d.rounded_rectangle([((W - bw) / 2), 252 * S, ((W + bw) / 2), 252 * S + bh], radius=bh // 2, fill=PRIMARY)
    return im.resize((164 * OUT_SCALE, 312 * OUT_SCALE), Image.LANCZOS)

def gen_dark_header():
    W, H = 150 * S, 57 * S
    im = Image.new('RGB', (W, H), DBG_BG)
    d = ImageDraw.Draw(im)
    d.rectangle([0, H - 3 * S, W, H], fill=PRIMARY)            # тонкая полоса снизу
    icn = load_icon(30)
    im.paste(icn, (8 * S, (H - icn.height) // 2), icn)
    F = gen_dark_fonts()
    f = F['hdr']
    y = (H - (f.size + 4)) // 2
    d.text((44 * S, y), 'DiskWarden', font=f, fill=DBG_FG)     # целиком влезает в 150px
    return im.resize((150 * OUT_SCALE, 57 * OUT_SCALE), Image.LANCZOS)

os.makedirs(ASSETS, exist_ok=True)
sb, hd = gen_sidebar(), gen_header()
sb.save(os.path.join(ASSETS, 'nsis-sidebar.bmp'))
hd.save(os.path.join(ASSETS, 'nsis-header.bmp'))
print('sidebar', sb.size, os.path.getsize(os.path.join(ASSETS, 'nsis-sidebar.bmp')), 'bytes')
print('header ', hd.size, os.path.getsize(os.path.join(ASSETS, 'nsis-header.bmp')), 'bytes')

# OCR-пак: тёмные welcome + header (перегенерируются всегда, дороже не хранить)
wcm = gen_welcome()
dhd = gen_dark_header()
wcm.save(os.path.join(ASSETS, 'welcome.bmp'))
dhd.save(os.path.join(ASSETS, 'header.bmp'))
print('welcome', wcm.size, os.path.getsize(os.path.join(ASSETS, 'welcome.bmp')), 'bytes')
print('darkhdr ', dhd.size, os.path.getsize(os.path.join(ASSETS, 'header.bmp')), 'bytes')

# Превью: макет страницы установщика 1:1 + зум 3x текстовых зон
page = Image.new('RGB', (493, 366), (255, 255, 255))
page.paste(sb, (0, 366 - 314))
page.paste(hd, (164, 0))
dv = ImageDraw.Draw(page)
dv.rectangle([164, 57, 493, 366], fill=(255, 255, 255))
dv.text((184, 80), 'Выбор папки установки', fill=(30, 30, 30))
dv.rectangle([184, 110, 460, 134], outline=(160, 160, 160))
dv.text((192, 116), 'C:\\Program Files\\DiskWarden', fill=(60, 60, 60))
dv.rectangle([340, 320, 400, 344], fill=PRIMARY)
dv.text((352, 326), 'Установить', fill=(255, 255, 255))
zoom = Image.new('RGB', (164 * 3 + 20, 120 * 3), BG)
zoom.paste(sb.crop((0, 180, 164, 280)).resize((164 * 3, 300), Image.NEAREST), (10, 30))
prev = Image.new('RGB', (493 + 164 * 3 + 30, 380), (230, 232, 231))
prev.paste(page, (5, 5))
prev.paste(zoom, (505, 5))
pv = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'nsis-preview-v2.png')
prev.save(pv)
print('preview', pv)
