import json, urllib.request

d = json.loads(urllib.request.urlopen("http://127.0.0.1:8811/api/disks/c?range=day", timeout=30).read())
print("C: temp:", d["temperatureC"], "smart attrs:", len(d["smart"]))
for a in d["smart"]:
    print(f"  {a['attrId']:3} {a['name'][:30]:30} val={a['value']:3} worst={a['worst']:3} thr={a['threshold']:3} raw={a['raw']}")
