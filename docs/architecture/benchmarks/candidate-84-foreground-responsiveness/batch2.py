import sys, os, time, shutil, sqlite3
sys.path.insert(0, '.')
from scenario import *
from batch1 import BINS, one

HOME = Path("/tmp/claude-1000/s/404857042889/scratchpad/c84/home")
SNAP = Path("/tmp/claude-1000/s/404857042889/scratchpad/c84/snap")
DB = HOME / ".local/share/pic-rs/library.db"
THUMBS = HOME / ".cache/pic-rs"

if not SNAP.exists():
    SNAP.mkdir()
    shutil.copy2(DB, SNAP / "library.db")
    shutil.copytree(THUMBS, SNAP / "pic-rs")


def alive():
    want = f"XDG_DATA_HOME={HOME / '.local/share'}".encode()
    for p in Path("/proc").iterdir():
        try:
            if p.name.isdigit() and want in (p / "environ").read_bytes().split(b"\0"):
                return True
        except OSError:
            pass
    return False


def restore(thumbs=True):
    deadline = time.time() + 60
    while alive() and time.time() < deadline:
        time.sleep(0.5)
    shutil.copy2(SNAP / "library.db", DB)
    for side in ("-wal", "-shm"):
        Path(str(DB) + side).unlink(missing_ok=True)
    shutil.rmtree(THUMBS, ignore_errors=True)
    if thumbs:
        shutil.copytree(SNAP / "pic-rs", THUMBS)
    else:
        THUMBS.mkdir(parents=True)


def quiet(r, pattern=r"PIC_THUMBNAIL|PIC_DECODE|PIC_SCAN|PIC_LIBRARY|PIC_IMPORT", quiet_s=10, min_s=15, max_s=420):
    start = r.now()

    def done():
        if r.now() - start > max_s:
            return True
        return r.now() - start > min_s and not r.lines_since(r.now() - quiet_s, pattern)
    return done


def thumbnails(r):
    r.mark("thumbs_start")
    r.load_done = quiet(r, r"PIC_THUMBNAIL|PIC_DECODE")


def scan(r):
    start_refresh(r)
    r.load_done = quiet(r)


def export_and_scan(r):
    export_all(r)
    exported = r.load_done
    time.sleep(1)
    start_refresh(r)
    scanned = quiet(r)
    r.load_done = lambda: exported() and scanned()


if __name__ == "__main__":
    plan = [("b2-84-thumbs-editor", "84", thumbnails, "editor", False),
            ("b2-84-scan-none", "84", scan, None, True)]
    for name, b, load, probe, thumbs in plan:
        restore(thumbs)
        one(name, b, load, probe)
        try:
            n = sqlite3.connect(DB).execute("select count(*) from photos").fetchone()[0]
            print("  photos_after", name, n, flush=True)
        except Exception as error:
            print("  photos_after", name, error, flush=True)
    restore(True)
