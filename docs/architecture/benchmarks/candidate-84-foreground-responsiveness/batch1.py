import sys, os, time, json, shutil
sys.path.insert(0, '.')
import c84
from scenario import *

BINS = {"main": "/tmp/claude-1000/s/404857042889/scratchpad/c84/bin/main/pic-rs",
        "84": "/tmp/claude-1000/s/404857042889/scratchpad/c84/bin/84/pic-rs"}


def open_editor(r):
    photo = edit_photo(r)
    select(r, [photo])
    t = r.now()
    c84.click(wait_shown(r, "button", "Edit"))
    first = r.wait_line(r"PIC_EDIT preview_display", t, 120)
    r.mark(f"editor_open_ms={(first[0] - t) * 1000:.0f}" if first else "editor_open_ms=timeout")
    time.sleep(0.5)
    return next(n for _, ro, nm, n in c84.walk(r.app(), limit=12000) if ro == "slider" and nm == "Exposure")


def transition(r):
    time.sleep(8)
    for cycle in range(4):
        r.mark(f"editor_cycle_open {cycle}")
        slider = open_editor(r)
        r.mark("sweep_start")
        for i in range(90):
            ts = r.now()
            c84.set_value(slider, 1.5 * ((i % 60) / 30 - 1))
            time.sleep(max(0.0, 1 / 30 - (r.now() - ts)))
        r.mark("sweep_end")
        c84.click(wait_shown(r, "button", "Close editor without saving"))
        r.mark(f"editor_cycle_closed {cycle}")
        time.sleep(4)


def join(r):
    select(r, [edit_photo(r)])
    t = r.now()
    r.mark("viewer_open")
    c84.click(wait_shown(r, "toggle button", "1:1"))
    first = r.wait_line(r"display_done", t, 120)
    r.mark(f"viewer_open_ms={(first[0] - t) * 1000:.0f}" if first else "viewer_open_ms=timeout")
    time.sleep(3)
    r.mark("viewer_end")


def repeated_exports(r):
    export_dir = r.home / "export"
    for k in range(3):
        if k:
            shutil.rmtree(export_dir, ignore_errors=True)
            export_dir.mkdir(parents=True)
            r.pub_base = len(r.lines_since(0, r"PIC_EXPORT stage=publish"))
        base = getattr(r, "pub_base", 0)
        export_all(r)
        r.load_done = lambda base=base: len(r.lines_since(0, r"PIC_EXPORT stage=publish")) - base >= r.load_n
        while not r.load_done():
            time.sleep(0.5)
        r.mark(f"export_done {k}")
        time.sleep(12)
        r.mark(f"export_settled {k}")
    r.load_done = lambda: True


def one(name, binary, load, probe, extra_env=None):
    os.environ["PIC_C84_BIN"] = BINS[binary]
    for k, v in (extra_env or {}).items():
        os.environ[k] = v
    try:
        run2(name, load, probe)
        print("done", name, flush=True)
    except Exception as error:  # keep the batch going
        print("FAILED", name, error, flush=True)
    finally:
        for k in (extra_env or {}):
            os.environ.pop(k, None)


if __name__ == "__main__":
    plan = []
    for rep in range(3):
        for b in ("main", "84"):
            plan += [(f"r-{b}-idle-editor-{rep}", b, idle_for(25), "editor", None),
                     (f"r-{b}-export-none-{rep}", b, export_all, None, None),
                     (f"r-{b}-export-editor-{rep}", b, export_all, "editor", None)]
    for b in ("main", "84"):
        plan += [(f"r-{b}-transition", b, export_all, transition, None),
                 (f"r-{b}-join-idle", b, idle_for(1), join, None),
                 (f"r-{b}-join-export", b, export_all, join, None),
                 (f"r-{b}-repeat", b, None, repeated_exports, None)]
    plan += [("r-84-arena2-export-none", "84", export_all, None, {"MALLOC_ARENA_MAX": "2"})]
    for spec in plan:
        one(*spec)
