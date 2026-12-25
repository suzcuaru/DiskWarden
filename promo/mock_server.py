# -*- coding: utf-8 -*-
"""Мок-сервер для промо-скриншотов DiskWarden: раздаёт out\ (реальный UI) + выдуманные /api данные."""
import json, os, random, time
from http.server import HTTPServer, BaseHTTPRequestHandler, SimpleHTTPRequestHandler
from urllib.parse import urlparse, parse_qs

ROOT = os.path.join(os.path.dirname(__file__), '..', 'out')
PORT = 8901
random.seed(42)
NOW = int(time.time() * 1000)
H = 3600 * 1000

MIME = {'.html':'text/html; charset=utf-8','.js':'text/javascript; charset=utf-8','.css':'text/css; charset=utf-8',
 '.json':'application/json','.svg':'image/svg+xml','.png':'image/png','.jpg':'image/jpeg','.ico':'image/x-icon',
 '.webp':'image/webp','.woff':'font/woff','.woff2':'font/woff2','.ttf':'font/ttf','.txt':'text/plain','.map':'application/json','.wasm':'application/wasm'}

def hist(n, base_used, temp, life=None, pending=None, realloc=None, tbw0=None):
    pts = []
    for i in range(n):
        t = NOW - (n - 1 - i) * H
        drift = random.uniform(-2e9, 3e9)
        p = {'t': t, 'used': max(0, base_used + i * 1.2e9 + drift),
             'tempC': temp + random.randint(-2, 2)}
        if life is not None: p['lifeP'] = life - random.randint(0, 1)
        if realloc is not None: p['realloc'] = realloc
        if pending is not None: p['pending'] = pending + random.choice([0, 0, 0, 1, -1])
        if tbw0 is not None: p['tbw'] = tbw0 + i * 2.4e9
        pts.append(p)
    return pts

def disk(id_, code, name, target, kind, driveType, model, fs, total, used, health, tempc,
         smart_source='nvme', protocol=None, cause=None, serial='S5H9NX0M123456', system=False,
         virtual=False, sp=None, life=None, slow=False, conn=True):
    return {'id': id_, 'code': code, 'name': name, 'target': target, 'kind': kind,
            'protocol': protocol, 'driveType': driveType, 'model': model, 'serialNumber': serial,
            'fileSystem': fs, 'totalBytes': total, 'usedBytes': used, 'freeBytes': total - used,
            'usagePercent': round(used / total * 100, 1), 'smartSupported': smart_source != 'unavailable',
            'smartSource': smart_source, 'virtualDisk': virtual, 'health': health, 'healthCause': cause,
            'isSystem': system, 'temperatureC': tempc, 'latencyMs': 0.4, 'scanSlow': slow,
            'sparkline': sp or hist(48, used, tempc or 40),
            'driveLife': life, 'connected': conn, 'lastSeenAt': NOW}

D_C = disk('disk-c', 'C', 'NVMe Samsung 970 EVO', 'C:\\', 'local', 'SSD', 'Samsung SSD 970 EVO 1TB', 'NTFS',
           1000204886016, 644245094400, 'healthy', 41, smart_source='nvme', system=True,
           life={'sparePercent': 92, 'wearPercent': 8, 'lifeLeftPercent': 96, 'tbwBytes': 41200000000000,
                 'ratedTbwBytes': 600000000000000, 'powerOnHours': 8723, 'powerCycles': 2412, 'unsafeShutdowns': 12})
D_D = disk('disk-d', 'D', 'HDD WD Red 4TB', 'D:\\', 'local', 'HDD', 'WDC WD40EFRX', 'NTFS',
           4000787030016, 3221225472000, 'warning', 44, smart_source='ata',
           cause='Нестабильные секторы (C5): 3',
           life={'sparePercent': 71, 'wearPercent': 29, 'lifeLeftPercent': 74, 'tbwBytes': 88100000000000,
                 'ratedTbwBytes': None, 'powerOnHours': 24980, 'powerCycles': 118, 'unsafeShutdowns': 3})
D_N = disk('disk-nas', 'N', 'NAS: Медиатека', 'N:\\', 'network', 'HDD', 'Synology DS920+', 'NTFS',
           12003412377600, 5905580032000, 'healthy', None, smart_source='unavailable', protocol='smb',
           cause=None, serial=None, conn=True)
D_E = disk('disk-e', 'E', 'USB Kingston DataTraveler', 'E:\\', 'portable', 'USB', 'Kingston DataTraveler 64GB', 'FAT32',
           64424509440, 61203283968, 'critical', 38, smart_source='ata',
           cause='Переназначенные секторы (05): 312 — диск умирает',
           life={'sparePercent': 4, 'wearPercent': 96, 'lifeLeftPercent': 3, 'tbwBytes': 9120000000000,
                 'ratedTbwBytes': 30000000000000, 'powerOnHours': 12400, 'powerCycles': 3880, 'unsafeShutdowns': 210})
DISKS = [D_C, D_D, D_N, D_E]

SETTINGS = {'autostart': True, 'startMinimized': True, 'confirmCleanup': False, 'animationsEnabled': True,
 'rulesPaused': False, 'logRetentionDays': 30, 'historyIntervalMin': 30, 'pollActivitySec': 5, 'pollTempSec': 60,
 'pollStateSec': 15, 'serviceBackground': True, 'serviceIdleActivitySec': 60, 'serviceIdleHistoryMin': 60,
 'detectRemovable': True, 'watchNetworkChanges': True, 'notifyProblems': True, 'notifyFreeSpace': True,
 'theme': 'system', 'textSizeDelta': 0, 'trayItemOpen': True, 'trayItemQuick': True, 'trayItemPause': True,
 'trayItemLogs': True, 'trayItemSettings': True, 'trayItemExit': True, 'trayHoverInfo': 'disks',
 'trayDisksMode': 'issues', 'usageWarnPercent': 85, 'usageCritPercent': 95, 'language': 'ru',
 'lanAccess': True, 'webPort': 5177, 'webPortActual': 5177, 'webPasswordSet': False,
 'lanUrls': ['http://192.168.1.10:5177'], 'webEnabled': True, 'apiEnabled': True, 'apiKey': ''}

STATS = {'disks': 4, 'localDisks': 2, 'networkDisks': 1, 'totalBytes': sum(d['totalBytes'] for d in DISKS if d['kind'] != 'network'),
 'freeBytes': sum(d['freeBytes'] for d in DISKS if d['kind'] != 'network'), 'activeRules': 7, 'logsToday': 23,
 'engineStartedAt': NOW - 26 * H, 'nextRunAt': NOW + 3 * H, 'indexedFiles': 128432,
 'dbSizeBytes': 193273528320}

RULES = [
 {'id': 'r1', 'name': 'Временные файлы старше 7 дней', 'diskId': None, 'diskName': None, 'diskKind': None,
  'path': 'C:\\Users\\%USERNAME%\\AppData\\Local\\Temp', 'fileTypes': '*', 'olderThanDays': 7,
  'triggerType': 'schedule', 'intervalHours': 24, 'usagePercent': None, 'freeSpaceMb': None,
  'includeSubfolders': True, 'deleteEmptyFolders': True, 'enabled': True, 'lastRunAt': NOW - 20 * H,
  'lastRunResult': 'Удалено 1 243 файла (2,1 ГБ)', 'nextRunAt': NOW + 4 * H, 'kind': 'files',
  'diskIds': ['*'], 'junkCategories': [], 'scheduleDays': [0, 1, 2, 3, 4, 5, 6], 'scheduleTime': '03:00'},
 {'id': 'r2', 'name': 'Кэш браузеров по расписанию', 'diskId': None, 'diskName': None, 'diskKind': None,
  'path': '', 'fileTypes': '*', 'olderThanDays': 3, 'triggerType': 'schedule', 'intervalHours': 168,
  'usagePercent': None, 'freeSpaceMb': None, 'includeSubfolders': True, 'deleteEmptyFolders': False,
  'enabled': True, 'lastRunAt': NOW - 3 * 24 * H, 'lastRunResult': 'Удалено 5 872 файла (7,4 ГБ)',
  'nextRunAt': NOW + 4 * 24 * H, 'kind': 'junk', 'diskIds': ['*'],
  'junkCategories': ['browsers', 'temp', 'recent'], 'scheduleDays': [6], 'scheduleTime': '04:30'},
 {'id': 'r3', 'name': 'Диск D при заполнении 90 %', 'diskId': 'disk-d', 'diskName': 'HDD WD Red 4TB',
  'diskKind': 'local', 'path': 'D:\\Загрузки', 'fileTypes': '*.tmp;*.log;*.old', 'olderThanDays': 14,
  'triggerType': 'usage', 'intervalHours': 6, 'usagePercent': 90, 'freeSpaceMb': None,
  'includeSubfolders': True, 'deleteEmptyFolders': True, 'enabled': True, 'lastRunAt': NOW - 52 * H,
  'lastRunResult': 'Порог не достигнут', 'nextRunAt': None, 'kind': 'files', 'diskIds': ['disk-d'],
  'junkCategories': [], 'scheduleDays': [], 'scheduleTime': None},
 {'id': 'r4', 'name': 'Дубликаты в Фото — раз в неделю', 'diskId': None, 'diskName': None, 'diskKind': None,
  'path': 'D:\\Фото', 'fileTypes': '*.jpg;*.png;*.mp4', 'olderThanDays': None, 'triggerType': 'schedule',
  'intervalHours': 168, 'usagePercent': None, 'freeSpaceMb': None, 'includeSubfolders': True,
  'deleteEmptyFolders': False, 'enabled': True, 'lastRunAt': NOW - 6 * 24 * H,
  'lastRunResult': 'Найдено 214 дубликатов (1,8 ГБ)', 'nextRunAt': NOW + 24 * H, 'kind': 'duplicates',
  'diskIds': ['disk-d'], 'junkCategories': [], 'scheduleDays': [0], 'scheduleTime': '05:00'}]

JUNK = [
 {'categoryId': 'temp', 'label': 'Временные файлы', 'path': 'C:\\Users\\Suzuc\\AppData\\Local\\Temp',
  'filesFound': 3241, 'bytes': 2274419503, 'samples': ['~DF8A32.tmp', 'chrome_installer.log', 'nsaF312.tmp'], 'available': True},
 {'categoryId': 'browsers', 'label': 'Кэш браузеров', 'path': 'C:\\Users\\Suzuc\\AppData\\Local\\*\\User Data\\*\\Cache',
  'filesFound': 18422, 'bytes': 7943216742, 'samples': ['f_0006ab', 'data_3.cache', 'Cache_Data\\f_012cd9'], 'available': True},
 {'categoryId': 'updates', 'label': 'Старые обновления Windows', 'path': 'C:\\Windows\\SoftwareDistribution\\Download',
  'filesFound': 812, 'bytes': 4412981248, 'samples': ['windows10.0-kb5044284-x64.cab'], 'available': True},
 {'categoryId': 'recycle', 'label': 'Корзина', 'path': '$Recycle.Bin', 'filesFound': 96, 'bytes': 524288000,
  'samples': ['$R04AXK2.pdf', '$RMTX901.pptx'], 'available': True}]

ARCHIVE = [
 {'id': 'a1', 'name': 'Скриншоты в архив по месяцам', 'sourcePath': 'C:\\Users\\Suzuc\\Pictures\\Screenshots',
  'targetPath': 'D:\\Архив\\Скриншоты', 'fileTypes': '*.png;*.jpg', 'dateSource': 'created', 'intervalHours': 24,
  'enabled': True, 'lastRunAt': NOW - 9 * H, 'lastRunResult': 'Перемещено 14 файлов', 'scheduleDays': [0,1,2,3,4,5,6],
  'scheduleTime': '12:00', 'triggerType': 'schedule', 'deviceKey': '', 'originalAction': 'move'},
 {'id': 'a2', 'name': 'Флешка E: — забрать документы', 'sourcePath': 'E:\\Документы', 'targetPath': 'D:\\С флешки',
  'fileTypes': '*.docx;*.xlsx;*.pdf', 'dateSource': 'moved', 'intervalHours': 0, 'enabled': True,
  'lastRunAt': NOW - 27 * H, 'lastRunResult': 'Перемещено 6 файлов (412 МБ)', 'scheduleDays': [], 'scheduleTime': None,
  'triggerType': 'onconnect', 'deviceKey': 'USB\\VID_0951&PID_1666\\0A1B2C3D', 'originalAction': 'move'}]

LOGS = []
def log(cat, sev, msg, ago_h, details=None):
    LOGS.append({'id': f'l{len(LOGS)+1}', 'category': cat, 'severity': sev, 'message': msg,
                 'details': details, 'createdAt': NOW - int(ago_h * H)})
log('smart', 'critical', 'USB Kingston DataTraveler: критическое состояние — 312 переназначенных секторов', 0.5)
log('smart', 'warning', 'HDD WD Red 4TB: 3 нестабильных сектора (C5) — следите за ростом', 0.6)
log('cleanup', 'success', 'Правило «Кэш браузеров по расписанию»: удалено 5 872 файла (7,4 ГБ)', 3.1)
log('cleanup', 'success', 'Правило «Временные файлы старше 7 дней»: удалено 1 243 файла (2,1 ГБ)', 20.2)
log('archive', 'success', '«Скриншоты в архив по месяцам»: перемещено 14 файлов', 9.2)
log('index', 'info', 'Индексация: 128 432 файла, OCR для 340 документов PDF готов', 11.0)
log('service', 'info', 'Служба DiskWarden запущена (автозапуск)', 26.0)
log('disks', 'info', 'Подключён сетевой том N:\\ (Synology DS920+)', 30.0)
log('cleanup', 'warning', 'Правило «Диск D при заполнении 90 %»: порог не достигнут (88,4 %)', 52.0)
log('smart', 'success', 'NVMe Samsung 970 EVO: состояние отличное, ресурс 96 %', 24.5)
log('archive', 'success', '«Флешка E: — забрать документы»: перемещено 6 файлов (412 МБ)', 27.4)
log('update', 'info', 'Установлена версия 2.8.3', 49.0)

SOURCES = [
 {'id': 's1', 'kind': 'disk', 'path': 'C:\\', 'enabled': True, 'auto': True, 'status': 'idle', 'error': '',
  'createdAt': NOW - 40 * 24 * H, 'lastScanAt': NOW - 11 * H, 'files': 98214, 'pending': 0, 'done': 98214,
  'failed': 12, 'ocrPending': 0},
 {'id': 's2', 'kind': 'folder', 'path': 'D:\\Документы', 'enabled': True, 'auto': True, 'status': 'idle',
  'error': '', 'createdAt': NOW - 22 * 24 * H, 'lastScanAt': NOW - 11 * H, 'files': 30218, 'pending': 0,
  'done': 30180, 'failed': 0, 'ocrPending': 340}]

SMART_C = [
 {'attrId': 5, 'name': 'Переназначенные секторы', 'value': 0, 'worst': 100, 'threshold': 10, 'raw': '0', 'status': 'ok'},
 {'attrId': 9, 'name': 'Наработка, часов', 'value': 8723, 'worst': 0, 'threshold': 0, 'raw': '8723', 'status': 'ok'},
 {'attrId': 170, 'name': 'Резервные блоки', 'value': 92, 'worst': 92, 'threshold': 10, 'raw': '92', 'status': 'ok'},
 {'attrId': 194, 'name': 'Температура', 'value': 41, 'worst': 70, 'threshold': 0, 'raw': '41', 'status': 'ok'},
 {'attrId': 241, 'name': 'Всего записано (TBW)', 'value': 0, 'worst': 0, 'threshold': 0, 'raw': '41,2 ТБ', 'status': 'ok'}]
SMART_D = [
 {'attrId': 5, 'name': 'Переназначенные секторы', 'value': 8, 'worst': 36, 'threshold': 36, 'raw': '8', 'status': 'caution'},
 {'attrId': 197, 'name': 'Нестабильные секторы (C5)', 'value': 3, 'worst': 100, 'threshold': 0, 'raw': '3', 'status': 'caution'},
 {'attrId': 9, 'name': 'Наработка, часов', 'value': 24980, 'worst': 0, 'threshold': 0, 'raw': '24980', 'status': 'ok'},
 {'attrId': 194, 'name': 'Температура', 'value': 44, 'worst': 60, 'threshold': 0, 'raw': '44', 'status': 'ok'}]
SMART_E = [
 {'attrId': 5, 'name': 'Переназначенные секторы', 'value': 312, 'worst': 0, 'threshold': 36, 'raw': '312', 'status': 'critical'},
 {'attrId': 173, 'name': 'Остаток ресурса', 'value': 3, 'worst': 3, 'threshold': 10, 'raw': '3', 'status': 'critical'},
 {'attrId': 174, 'name': 'Аварийные отключения', 'value': 210, 'worst': 0, 'threshold': 0, 'raw': '210', 'status': 'caution'}]

def activity(n, scale):
    pts = []
    for i in range(n):
        base = scale * (0.15 + abs(random.gauss(0.4, 0.3)))
        pts.append({'t': NOW - (n - 1 - i) * 60000, 'r': max(0, base + random.uniform(-2e6, 4e6)),
                    'w': max(0, base * 0.5 + random.uniform(-1e6, 2e6)), 'u': min(100, max(2, random.gauss(28, 18)))})
    return pts

def temps(n, base):
    return [{'t': NOW - (n - 1 - i) * 600000, 'v': base + random.randint(-3, 3)} for i in range(n)]

MAINT = {'dbSizeBytes': 193273528320, 'backupDir': 'D:\\Backups\\DiskWarden', 'lastBackupAt': NOW - 5 * 24 * H,
 'backups': [{'name': 'data-2026-12-17.db', 'size': 176093659, 'at': NOW - 5 * 24 * H},
             {'name': 'data-2026-12-10.db', 'size': 170917376, 'at': NOW - 12 * 24 * H},
             {'name': 'data-2026-12-03.db', 'size': 167772160, 'at': NOW - 19 * 24 * H}]}

STATE = {'version': '2.8.3', 'hostName': 'WORKSTATION', 'disks': DISKS, 'settings': SETTINGS, 'stats': STATS}

def handle_api(path, q):
    if path == '/api/state': return STATE
    if path == '/api/settings': return SETTINGS
    if path == '/api/locales': return {'language': 'ru'}
    if path.startswith('/api/locales/'): return {}
    if path == '/api/rules': return RULES
    if path == '/api/junk/categories': return JUNK
    if path == '/api/archive-rules': return ARCHIVE
    if path == '/api/logs': return LOGS
    if path == '/api/index/status': return {'scanning': False, 'totals': {'files': 128432, 'pending': 0, 'done': 128432, 'failed': 12, 'ocrPending': 340}}
    if path == '/api/index/sources': return SOURCES
    if path == '/api/index/job': return {'ok': True, 'done': True, 'phase': 'extract', 'filesDone': 30218, 'filesTotal': 30218, 'currentPath': '', 'errors': 2, 'summary': 'Проиндексировано 30 218 файлов'}
    if path == '/api/index/ocr-pack': return {'installed': True, 'version': '1.1.0', 'model': 'rus+eng (fast)', 'path': 'C:\\ProgramData\\DiskWarden\\ocr', 'missing': []}
    if path == '/api/duplicates/ignored': return []
    if path == '/api/service/status': return {'installed': True, 'running': True, 'state': 'running', 'startType': 'auto', 'exitCode': 0}
    if path == '/api/maintenance': return MAINT
    if path == '/api/update/status': return {'checking': False, 'current': True, 'latestVersion': '2.8.3', 'downloadUrl': '', 'error': ''}
    if path == '/api/mcp': return {'enabled': True, 'running': True, 'port': 8765, 'apiKeySet': True, 'error': ''}
    if path == '/api/access': return {'lanAccess': True, 'webPortActual': 5177, 'webPasswordSet': False, 'apiEnabled': True, 'apiKey': '', 'lanUrls': ['http://192.168.1.10:5177']}
    if path.startswith('/api/disks/'):
        parts = path.split('/')
        did = parts[3] if len(parts) > 3 else ''
        d = next((x for x in DISKS if x['id'] == did), DISKS[0])
        tail = parts[4] if len(parts) > 4 else ''
        if tail == 'activity': return activity(120, 40e6 if d['kind'] != 'network' else 12e6)
        if tail == 'temps': return temps(120, d['temperatureC'] or 33)
        return {**d, 'smart': {'disk-c': SMART_C, 'disk-d': SMART_D, 'disk-e': SMART_E, 'disk-nas': []}.get(did, []),
                'history': hist(56, d['usedBytes'], d['temperatureC'] or 33, life=(d['driveLife'] or {}).get('lifeLeftPercent'),
                                realloc=8 if did == 'disk-d' else (312 if did == 'disk-e' else None),
                                pending=3 if did == 'disk-d' else None, tbw0=(d['driveLife'] or {}).get('tbwBytes'))}
    return {'error': 'not found'}

class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw): super().__init__(*a, directory=ROOT, **kw)
    def log_message(self, *a): pass
    def do_POST(self):
        p = urlparse(self.path).path
        try:
            n = int(self.headers.get('Content-Length') or 0)
            raw = self.rfile.read(n) if n else b'{}'
            try:
                req = json.loads(raw.decode('utf-8') or '{}')
            except Exception:
                req = {}
            body = json.dumps(handle_post(p, req), ensure_ascii=False)
            self.send_response(200)
            self.send_header('Content-Type', 'application/json; charset=utf-8')
            self.send_header('Content-Length', str(len(body.encode('utf-8'))))
            self.end_headers(); self.wfile.write(body.encode('utf-8'))
        except Exception as e:
            self.send_error(500, str(e)); return

    def do_GET(self):
        p = urlparse(self.path).path
        if p.startswith('/api/'):
            try:
                data = handle_api(p, parse_qs(urlparse(self.path).query))
                body = json.dumps(data, ensure_ascii=False).encode('utf-8')
                self.send_response(200)
                self.send_header('Content-Type', 'application/json; charset=utf-8')
                self.send_header('Cache-Control', 'no-store')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers(); self.wfile.write(body)
            except Exception as e:
                self.send_error(500, str(e)); return
            return
        f = p.lstrip('/')
        if f == '' or f.endswith('/'): f += 'index.html'
        full = os.path.normpath(os.path.join(ROOT, f))
        if not full.startswith(os.path.normpath(ROOT)) or not os.path.isfile(full):
            full = os.path.join(ROOT, 'index.html')  # SPA fallback
        ext = os.path.splitext(full)[1].lower()
        try:
            body = open(full, 'rb').read()
        except OSError:
            self.send_error(404); return
        self.send_response(200)
        self.send_header('Content-Type', MIME.get(ext, 'application/octet-stream'))
        self.send_header('Cache-Control', 'no-store' if ext == '.html' else 'public, max-age=31536000, immutable')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers(); self.wfile.write(body)


# ── POST-заглушки: скан мусора/дубликатов, запуск очистки и прочие действия ──
BIG = [
    {'p': 'C:\\Users\\Suzuc\\Videos\\OBS\\Запись_2026-11-30 21-40.mkv', 's': 3_122_000_000, 'm': 1733000000},
    {'p': 'C:\\Program Files\\Adobe\\Adobe Premiere Pro\\Temporary HD Cache Files\\untitled.prproj', 's': 1_610_000_000, 'm': 1732400000},
    {'p': 'C:\\Users\\Suzuc\\Downloads\\ubuntu-26.04-desktop-amd64.iso', 's': 612_000_000, 'm': 1729800000},
]
OLD = [
    {'p': 'C:\\Users\\Suzuc\\Documents\\Архив\\Отчёты 2021\\сводка_2021.xlsx', 's': 42_000_000, 'm': 1638400000},
    {'p': 'C:\\Users\\Suzuc\\Pictures\\Камера\\IMG_2019_06_14.jpg', 's': 8_400_000, 'm': 1560500000},
    {'p': 'D:\\Бэкапы\\old-site-backup.tar.gz', 's': 210_000_000, 'm': 1640900000},
]
KNOWN = [
    {'p': 'C:\\Windows\\Temp\\hiber_rf_state.tmp', 's': 96_000_000, 'm': 1734300000},
    {'p': 'C:\\Windows\\Logs\\DISM\\dism_2026-03-12_14-22.log', 's': 41_000_000, 'm': 1734300000},
    {'p': 'C:\\Users\\Suzuc\\AppData\\Local\\Temp\\ocr_cache_1183.bin', 's': 18_000_000, 'm': 1734100000},
]
def _djunk(disk_id, code, target, scale=1):
    return {
        'diskId': disk_id, 'code': code, 'target': target,
        'big': BIG if scale else [], 'bigBytes': sum(f['s'] for f in BIG) * scale,
        'old': OLD if scale else [], 'oldBytes': sum(f['s'] for f in OLD) * scale,
        'known': KNOWN if scale else [], 'knownBytes': sum(f['s'] for f in KNOWN) * scale,
    }
def handle_post(p, req):
    if p == '/api/cleanup/scan':
        ids = req.get('diskIds') or []
        by = {'disk-c': _djunk('disk-c', 'C', 'C:\\'), 'disk-d': _djunk('disk-d', 'D', 'D:\\')}
        junk = [by.get(i) for i in ids if i in by] or [_djunk('disk-c', 'C', 'C:\\')]
        _c = handle_api('/api/junk/categories', {})
        cats = _c.get('categories', []) if isinstance(_c, dict) else (_c or [])
        return {'scope': 'disks', 'junk': junk, 'categories': cats,
                'diskIds': ids or ['disk-c'], 'durationMs': 8420}
    if p == '/api/duplicates/scan':
        return {'diskId': (req.get('diskIds') or ['disk-c'])[0], 'diskKind': 'local',
                'scannedFiles': 41_200, 'durationMs': 8200, 'groups': [], 'totalWasted': 0,
                'note': 'Дубликаты не найдены'}
    if p == '/api/cleanup/run':
        return {'freedBytes': 15_236_000_000, 'filesTotal': 21_990}
    if p == '/api/cleanup/progress':
        return {'step': 10, 'total': 10, 'files': 21_990, 'bytes': 15_236_000_000, 'label': 'Готово'}
    return {'ok': True}

if __name__ == '__main__':
    print('mock server on http://127.0.0.1:%d, root=%s' % (PORT, ROOT))
    HTTPServer(('127.0.0.1', PORT), Handler).serve_forever()
