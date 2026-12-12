"""Candidate 84 scenarios: one background load per session, foreground probes on top."""
import json
import shutil
import sqlite3
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import c84  # noqa: E402

S = c84.Atspi.StateType.SHOWING
ROOT = c84.ROOT
DB = ROOT / "home/.local/share/pic-rs/library.db"
EDIT_PHOTO = "DSC_1255.NEF"
LOAD_SET = [
    "Canon_EOS_6D.CR2", "Canon_EOS_RP.CR3", "DSC_1284.NEF", "Fujifilm_X-T3.RAF", "Nikon_D800.NEF",
    "Nikon_D850.NEF", "Panasonic_DC-G9.RW2", "Ricoh_GR_III.DNG", "Sony_ILCE-7M3.ARW", "Z5_DX_lossless.NEF",
]


def shown(r, role=None, name=None):
    for _, ro, n, node in c84.walk(r.app(), limit=12000):
        if (role is None or ro == role) and (name is None or n == name):
            try:
                if node.get_state_set().contains(S):
                    return node
            except c84.GLib.Error:
                pass
    return None


def wait_shown(r, role, name, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        node = shown(r, role, name)
        if node:
            return node
        time.sleep(0.2)
    raise RuntimeError(f"{role} {name!r} never showed")


def table(r):
    cell = c84.find(r.app(), role="table cell")
    return cell.get_parent()


def edit_photo(r):
    names = [table(r).get_child_at_index(i).get_name() for i in range(table(r).get_child_count())]
    if EDIT_PHOTO in names:
        return EDIT_PHOTO
    return next(n for n in names if n.startswith("DSC_"))


def select(r, names):
    t = table(r)
    sel = t.get_selection_iface()
    sel.clear_selection()
    index = {t.get_child_at_index(i).get_name(): i for i in range(t.get_child_count())}
    for name in names:
        sel.select_child(index[name])
    time.sleep(0.5)


def start_export(r, names, size=None):
    select(r, names)
    c84.click(wait_shown(r, "button", "Export"))
    time.sleep(1.0)
    exports = [n for _, ro, nm, n in c84.walk(r.app(), limit=12000)
               if ro == "button" and nm == "Export" and n.get_state_set().contains(S)]
    r.mark("export_start")
    c84.click(exports[-1])  # PIC_C84_EXPORT_DIR answers the folder chooser


def start_print(r, names):
    select(r, names)
    c84.click(wait_shown(r, "button", "Print"))
    time.sleep(1.5)
    prints = [n for _, ro, nm, n in c84.walk(r.app(), limit=12000)
              if ro == "button" and nm == "Print" and n.get_state_set().contains(S)]
    r.mark("print_start")
    c84.click(prints[-1])


def cancel_system_print_dialog(r, timeout=300):
    """The system print dialog follows the preparation; cancel it."""
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        for i in range(r.app().get_child_count()):
            w = r.app().get_child_at_index(i)
            if w and w.get_role_name() == "dialog" and w.get_name() not in ("", None) and "Print" in w.get_name():
                cancel = c84.find(w, role="button", name="Cancel")
                if cancel:
                    r.mark("print_dialog")
                    c84.click(cancel)
                    return True
        time.sleep(0.3)
    return False


def start_refresh(r):
    c84.click(wait_shown(r, "toggle button", "More photo actions"))
    time.sleep(0.8)
    r.mark("refresh_start")
    c84.click(wait_shown(r, "button", "Refresh library"))


def editor_sweep(r, steps=150, interval=1 / 30):
    select(r, [EDIT_PHOTO])
    t = r.now()
    c84.click(wait_shown(r, "button", "Edit"))
    first = r.wait_line(r"PIC_EDIT preview_display", t, 120)
    opened = (first[0] - t) if first else None
    r.mark(f"editor_open_ms={opened and opened * 1000:.0f}")
    time.sleep(1.0)
    slider = None
    for _, ro, nm, n in c84.walk(r.app(), limit=12000):
        if ro == "slider" and nm == "Exposure":
            slider = n
    sets = []
    r.mark("sweep_start")
    for i in range(steps):
        value = 1.5 * ((i % 60) / 30 - 1)  # -1.5 .. +1.5 sawtooth
        ts = r.now()
        c84.set_value(slider, value)
        sets.append(ts)
        time.sleep(max(0.0, interval - (r.now() - ts)))
    time.sleep(1.0)
    r.mark("sweep_end")
    close = shown(r, "button", "Close editor without saving")
    if close:
        c84.click(close)
    time.sleep(1.5)
    return {"editor_open_s": opened, "sets": sets}


def viewer_nav(r, seconds=16):
    select(r, [EDIT_PHOTO])
    r.mark("viewer_open")
    c84.click(wait_shown(r, "toggle button", "1:1"))
    time.sleep(seconds)
    r.mark("viewer_end")


def run(name, load, setup=None, nav=True, settle=8):
    r = c84.Run(name)
    for f in (r.home).glob("*.jpg"):
        f.unlink()
    if setup:
        setup()
    export_dir = r.home / "export"
    shutil.rmtree(export_dir, ignore_errors=True)
    export_dir.mkdir(parents=True)
    r.env_extra = {"PIC_C84_AUTONAV_MS": "700", "PIC_C84_EXPORT_DIR": str(export_dir)}
    out = {}
    try:
        r.start()
        wait_shown(r, "table cell", EDIT_PHOTO, 60)
        time.sleep(3)
        r.mark("load_start")
        if load:
            load(r)
        time.sleep(1.0)
        out["sweep"] = editor_sweep(r)
        if nav:
            viewer_nav(r)
        if name.startswith("print"):
            out["print_dialog"] = cancel_system_print_dialog(r)
        r.mark("probes_done")
        time.sleep(settle)
        r.mark("settled")
    finally:
        r.quit()
        (r.dir / "result.json").write_text(json.dumps(out))
    return r, out


# ---- round 2: loads over the whole selection, probes until the load ends ----

def select_all(r):
    sel = table(r).get_selection_iface()
    sel.clear_selection()
    sel.select_all()
    time.sleep(0.5)
    return sel.get_n_selected_children()


def export_all(r):
    n = select_all(r)
    c84.click(wait_shown(r, "button", "Export"))
    time.sleep(1.0)
    exports = [x for _, ro, nm, x in c84.walk(r.app(), limit=12000)
               if ro == "button" and nm == "Export" and x.get_state_set().contains(S)]
    r.mark(f"export_start n={n}")
    c84.click(exports[-1])
    r.load_n = n
    r.load_done = lambda: len(r.lines_since(0, r"PIC_EXPORT stage=publish")) >= r.load_n


def print_all(r):
    n = select_all(r)
    c84.click(wait_shown(r, "button", "Print"))
    time.sleep(2.0)
    prints = [x for _, ro, nm, x in c84.walk(r.app(), limit=12000)
              if ro == "button" and nm == "Print" and x.get_state_set().contains(S)]
    r.mark(f"print_start n={n}")
    c84.click(prints[-1])
    r.load_n = n

    def done():
        for i in range(r.app().get_child_count()):
            w = r.app().get_child_at_index(i)
            if w and w.get_role_name() == "dialog" and "Print" in (w.get_name() or "") and w.get_name() != "Print Photos":
                cancel = c84.find(w, role="button", name="Cancel")
                if cancel:
                    r.mark("print_dialog")
                    c84.click(cancel)
                    return True
        return False
    r.load_done = done


def editor_probe(r, photo=None, burst=150, interval=1 / 30, max_s=400):
    """Open the editor, then sweep Exposure in bursts until the load ends."""
    photo = photo or edit_photo(r)
    r.mark(f"edit_photo={photo}")
    select(r, [photo])
    t = r.now()
    c84.click(wait_shown(r, "button", "Edit"))
    first = r.wait_line(r"PIC_EDIT preview_display", t, 180)
    r.mark(f"editor_open_ms={(first[0] - t) * 1000:.0f}" if first else "editor_open_ms=timeout")
    time.sleep(0.5)
    slider = next(n for _, ro, nm, n in c84.walk(r.app(), limit=12000) if ro == "slider" and nm == "Exposure")
    sets = []
    start = r.now()
    bursts = 0
    while r.now() - start < max_s:
        r.mark("sweep_start")
        for i in range(burst):
            ts = r.now()
            c84.set_value(slider, 1.5 * ((i % 60) / 30 - 1))
            sets.append(ts)
            time.sleep(max(0.0, interval - (r.now() - ts)))
        r.mark("sweep_end")
        bursts += 1
        if getattr(r, "load_done", lambda: True)():
            break
        time.sleep(0.5)
    r.mark(f"load_done_seen bursts={bursts}")
    return sets


def viewer_probe(r, max_s=400):
    select(r, [edit_photo(r)])
    r.mark("viewer_open")
    c84.click(wait_shown(r, "toggle button", "1:1"))
    start = r.now()
    while r.now() - start < max_s:
        time.sleep(1.0)
        if r.now() - start > 12 and getattr(r, "load_done", lambda: True)():
            break
    r.mark("viewer_end")


def run2(name, load, probe, settle=10, autonav="700"):
    r = c84.Run(name)
    export_dir = r.home / "export"
    shutil.rmtree(export_dir, ignore_errors=True)
    export_dir.mkdir(parents=True)
    r.env_extra = {"PIC_C84_AUTONAV_MS": autonav, "PIC_C84_EXPORT_DIR": str(export_dir)}
    out = {}
    try:
        r.start()
        wait_shown(r, "table cell", None, 90)
        time.sleep(3)
        r.mark("load_start")
        if load:
            load(r)
            time.sleep(0.5)
        if probe == "editor":
            out["sweep"] = {"sets": editor_probe(r)}
        elif probe == "viewer":
            viewer_probe(r)
        elif callable(probe):
            out["probe"] = probe(r)
        else:
            while not r.load_done():
                time.sleep(0.5)
        while load and not r.load_done():
            time.sleep(0.5)
        r.mark("load_end_seen")
        r.mark("probes_done")
        time.sleep(settle)
        r.mark("settled")
    finally:
        r.quit()
        (r.dir / "result.json").write_text(json.dumps(out))
    return r, out


def idle_for(seconds):
    def load(r):
        start = r.now()
        r.load_done = lambda: r.now() - start > seconds
    return load


def with_nice(load, nice=10):
    """Experiment: every worker thread named plain `pic-rs` (all but the
    GTK main thread and Mesa's named driver threads) at `nice`."""
    import os
    import threading as _t

    def wrapped(r):
        def loop():
            while not r.stop.is_set():
                try:
                    for task in Path(f"/proc/{r.pid}/task").iterdir():
                        tid = int(task.name)
                        if tid == r.pid:
                            continue
                        if (task / "comm").read_text().strip() == "pic-rs":
                            try:
                                os.setpriority(os.PRIO_PROCESS, tid, nice)
                            except OSError:
                                pass
                except OSError:
                    pass
                time.sleep(0.5)
        _t.Thread(target=loop, daemon=True).start()
        r.mark(f"nice={nice}")
        load(r)
    return wrapped
