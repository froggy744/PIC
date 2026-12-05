#!/usr/bin/env python3
"""Fetch PIC's RAW test fixtures into a folder outside the repository and verify them.

Usage: scripts/raw-fixtures/fetch.py [DIR]   (default: $PIC_RAW_FIXTURES or ~/.local/share/pic-raw-fixtures)

Public fixtures (fixtures.json "public", CC0, raw.pixls.us) download in parallel with
connect and total timeouts; verified files are reused; a slow or failed download is
skipped and reported. Private fixtures are the owner's own photos: copy them by hand
into DIR/private/ (sources in fixtures.json); this script only verifies them.
Nothing here is ever committed except this script and the manifest.
"""
import concurrent.futures as cf, hashlib, json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
DIR = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.environ.get(
    "PIC_RAW_FIXTURES", os.path.expanduser("~/.local/share/pic-raw-fixtures")))
MANIFEST = json.load(open(os.path.join(HERE, "fixtures.json")))

def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

def fetch(entry):
    path = os.path.join(DIR, entry["file"])
    if os.path.exists(path) and sha256(path) == entry["sha256"]:
        return entry["file"], "ok (cached)"
    tmp = path + ".part"
    r = subprocess.run(["curl", "-sS", "-L", "--connect-timeout", "15", "--max-time", "420",
                        "-o", tmp, entry["url"].replace(" ", "%20")], capture_output=True, text=True)
    if r.returncode != 0:
        return entry["file"], f"SKIPPED: curl exit {r.returncode} {r.stderr.strip()[:80]}"
    if sha256(tmp) != entry["sha256"]:
        return entry["file"], "SKIPPED: sha256 mismatch"
    os.replace(tmp, path)
    return entry["file"], "ok (downloaded)"

os.makedirs(os.path.join(DIR, "private"), exist_ok=True)
with cf.ThreadPoolExecutor(6) as pool:
    for name, status in pool.map(fetch, MANIFEST["public"]):
        print(f"{name}: {status}")
for entry in MANIFEST["private"]:
    path = os.path.join(DIR, entry["file"])
    if not os.path.exists(path):
        status = f"MISSING: copy from {entry['source']}"
    else:
        status = "ok" if sha256(path) == entry["sha256"] else "SHA256 MISMATCH"
    print(f"{entry['file']}: {status}")
print(f"fixtures: {DIR}")
