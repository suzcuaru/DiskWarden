# -*- coding: utf-8 -*-
"""Смоук-тест всех функций DiskWarden API. Запуск: python -X utf8 apitest.py [порт]"""
import json, urllib.request, sys

B = f"http://127.0.0.1:{sys.argv[1] if len(sys.argv) > 1 else 8799}"
ok = fail = 0

def req(method, path, body=None, timeout=1800):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + path, data=data, method=method, headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=timeout) as resp:
            ct = resp.headers.get("content-type", "")
            return resp.status, (json.loads(resp.read()) if "json" in ct else b"")
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read())
        except Exception:
            return e.code, None

def check(name, cond, extra=""):
    global ok, fail
    if cond:
        ok += 1; print(f"PASS {name} {extra}")
    else:
        fail += 1; print(f"FAIL {name} {extra}")

# 1 состояние: реальные диски
s, d = req("GET", "/api/state", timeout=30)
check("GET /api/state", s == 200 and d and len(d["disks"]) > 0, f"дисков={len(d['disks'])} сетевых={d['stats']['networkDisks']}")
for x in d["disks"]:
    print("   диск:", x["name"], x["kind"], x["model"], f"temp={x['temperatureC']}")
check("диски локальные", all(x["kind"] == "local" for x in d["disks"]))
check("UI-статика", req("GET", "/", timeout=15)[0] == 200)

# 2 настройки
s, d2 = req("PUT", "/api/settings", {"textSizeDelta": 2}, timeout=15)
check("PUT /api/settings", s == 200 and d2["textSizeDelta"] == 2)
req("PUT", "/api/settings", {"textSizeDelta": 0}, timeout=15)

# 3 детали диска
did = d["disks"][0]["id"]
s, dd = req("GET", f"/api/disks/{did}?range=day", timeout=30)
check("GET /api/disks/id", s == 200 and dd and "history" in dd, f"SMART={len(dd.get('smart', []))} temp={dd.get('temperatureC')}")

# 4 правила: полный жизненный цикл
s, r = req("POST", "/api/rules", {"name": "autotest", "path": "C:/Windows/Temp", "triggerType": "schedule", "intervalHours": 24, "diskId": did})
check("POST /api/rules", s == 200 and r and r.get("id"), str(r)[:60])
rid = r.get("id", "")
s, rl = req("GET", "/api/rules", timeout=30)
check("GET /api/rules", s == 200 and any(x["id"] == rid for x in rl))
check("PUT /api/rules/id", req("PUT", f"/api/rules/{rid}", {"enabled": False}, timeout=15)[0] == 200)
s, rr = req("POST", f"/api/rules/{rid}/run", timeout=120)
check("POST /api/rules/id/run", s == 200 and rr and "freedBytes" in rr, str(rr)[:60])
check("DELETE /api/rules/id", req("DELETE", f"/api/rules/{rid}", timeout=15)[0] == 200)

# 5 архивация
s, ar = req("POST", "/api/archive-rules", {"name": "autotest arch", "sourcePath": "C:/Windows/Temp", "targetPath": "C:/Windows/Temp/zz_arch", "fileTypes": "*.log"})
check("POST /api/archive-rules", s == 200 and ar.get("ok"))
aid = ar.get("id", "")
s, ap = req("GET", f"/api/archive-rules/{aid}/preview", timeout=60)
check("archive preview", s == 200 and ap and "globalIndex" in ap)
check("PUT archive", req("PUT", f"/api/archive-rules/{aid}", {"enabled": False}, timeout=15)[0] == 200)
check("DELETE archive", req("DELETE", f"/api/archive-rules/{aid}", timeout=15)[0] == 200)

# 6 очистка (реальный скан)
s, cs = req("POST", "/api/cleanup/scan", {"diskId": did}, timeout=600)
tot = sum(c["bytes"] for c in cs["categories"])
check("cleanup scan", s == 200 and cs and len(cs["categories"]) == 8, f"мусора={tot/2**30:.2f} ГБ")

# 7 индексация (реальный обход — долго)
s, ix = req("PUT", f"/api/index/{did}", {"enabled": True}, timeout=15)
check("PUT index enable", s == 200 and ix.get("enabled"))
check("API жив при сканировании", req("GET", "/api/settings", timeout=15)[0] == 200)
s, isc = req("POST", f"/api/index/{did}/scan")
check("index scan", s == 200 and isc and isc.get("filesCount", 0) > 1000, f"файлов={isc.get('filesCount')}")
s, sr = req("GET", "/api/index/search?q=notepad&limit=10", timeout=60)
check("index search", s == 200 and sr.get("total", 0) >= 1, f"найдено={sr.get('total')}")
check("GET /api/index", req("GET", "/api/index", timeout=30)[0] == 200)

# 8 журнал
s, lg = req("GET", "/api/logs?limit=50", timeout=30)
check("GET /api/logs", s == 200 and lg and lg["total"] >= 1, f"записей={lg['total']}")
check("logs export md", req("GET", "/api/logs/export?format=md", timeout=60)[0] == 200)
check("DELETE logs", req("DELETE", "/api/logs", timeout=30)[0] == 200)

# 9 дубликаты (маленькая системная папка)
s, ds = req("POST", "/api/duplicates/scan", {"diskId": did, "minSizeMb": 1, "path": "C:/Windows/Fonts"}, timeout=600)
check("duplicates scan", s == 200 and ds and "groups" in ds, f"групп={len(ds['groups'])}")

# 10 сброс
check("admin reset", req("POST", "/api/admin/reset", timeout=60)[0] == 200)

print(f"\n═══ ИТОГ: PASS={ok} FAIL={fail}")
sys.exit(1 if fail else 0)
