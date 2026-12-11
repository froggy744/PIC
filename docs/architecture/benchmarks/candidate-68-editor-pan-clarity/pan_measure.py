#!/usr/bin/env python3
"""Editor pan cost, clarity off vs on, at Fit and 1:1, on the live app (native Wayland).

Throwaway HOME/XDG dirs; real photo passed on the command line. Pan = stepping the
canvas ScrolledWindow scrollbars over AT-SPI (same adjustment -> set_view -> render
path a drag uses). GPU time = delta of drm-engine-gfx in /proc/PID/fdinfo.
usage: pan_measure.py PHOTO OUTDIR [dump|measure]
"""
import os, pwd, re, subprocess, sys, tempfile, time

import pyatspi

REPO = "/home/peet/PIC"
PHOTO, OUT = sys.argv[1], sys.argv[2]
MODE = sys.argv[3] if len(sys.argv) > 3 else "measure"
os.makedirs(OUT, exist_ok=True)
LOG = os.path.join(OUT, "app.log")
proc = None
ROLES = {pyatspi.ROLE_PUSH_BUTTON, pyatspi.ROLE_TOGGLE_BUTTON, pyatspi.ROLE_SLIDER,
         pyatspi.ROLE_SCROLL_BAR, pyatspi.ROLE_SPIN_BUTTON, pyatspi.ROLE_RADIO_BUTTON}


def gpu_ns(pid):
    seen = {}
    for fd in os.listdir(f"/proc/{pid}/fdinfo"):
        try:
            text = open(f"/proc/{pid}/fdinfo/{fd}").read()
        except OSError:
            continue
        cid = re.search(r"drm-client-id:\s*(\d+)", text)
        gfx = re.search(r"drm-engine-gfx:\s*(\d+)", text)
        if cid and gfx:
            seen[cid.group(1)] = int(gfx.group(1))
    return sum(seen.values())


def log_size():
    return os.path.getsize(LOG)


def log_since(offset):
    with open(LOG, errors="replace") as f:
        f.seek(offset)
        return f.read()


def wait_log(pattern, offset, timeout=60):
    end = time.time() + timeout
    while time.time() < end:
        if re.search(pattern, log_since(offset)):
            return True
        if proc.poll() is not None:
            sys.exit(f"app exited, see {LOG}")
        time.sleep(0.2)
    return False


def walk(node, depth=0):
    if node is None or depth > 80:
        return
    try:
        yield node
        for i in range(node.childCount):
            yield from walk(node.getChildAtIndex(i), depth + 1)
    except Exception:
        return


def app_node():
    desktop = pyatspi.Registry.getDesktop(0)
    for i in range(desktop.childCount):
        a = desktop.getChildAtIndex(i)
        try:
            if a and a.get_process_id() == proc.pid:
                return a
        except Exception:
            pass
    return None


def showing(n):
    try:
        return n.getState().contains(pyatspi.STATE_SHOWING)
    except Exception:
        return False


def nodes(role, name=None):
    return [n for n in walk(app_node())
            if n.getRole() == role and (name is None or n.name == name) and showing(n)]


def press(name, roles=(pyatspi.ROLE_PUSH_BUTTON, pyatspi.ROLE_TOGGLE_BUTTON)):
    for n in walk(app_node()):
        if n.name == name and n.getRole() in roles and showing(n):
            n.queryAction().doAction(0)
            return
    sys.exit(f"button {name!r} not found")


def set_slider(name, value):
    hits = nodes(pyatspi.ROLE_SLIDER, name)
    if not hits:
        sys.exit(f"slider {name!r} not found")
    hits[0].queryValue().currentValue = value
    return hits[0].queryValue().currentValue


def dump():
    for n in walk(app_node()):
        try:
            if n.getRole() in ROLES and showing(n):
                extra = ""
                try:
                    v = n.queryValue()
                    extra = f" val={v.currentValue:.3f} [{v.minimumValue:.1f},{v.maximumValue:.1f}]"
                except Exception:
                    pass
                print(n.getRoleName(), repr(n.name), extra, flush=True)
        except Exception:
            pass


def canvas_scrollbars():
    """Scrollbars with a real range (the editor canvas at 1:1)."""
    bars = []
    for n in walk(app_node()):
        if n.getRole() != pyatspi.ROLE_SCROLL_BAR:
            continue
        v = n.queryValue()
        print("   scrollbar", repr(n.name), v.minimumValue, v.maximumValue, v.currentValue, showing(n), flush=True)
        if v.maximumValue - v.minimumValue > 50:
            bars.append(n)
    return bars


def pan(bars, steps=60, step_s=0.016, sweeps=4):
    """Sweep every movable scrollbar back and forth, one step per frame interval."""
    ranges = []
    for n in bars:
        v = n.queryValue()
        lo, hi = v.minimumValue, v.maximumValue
        # Sweep the middle 60% so every step really moves.
        ranges.append((v, lo + (hi - lo) * 0.2, lo + (hi - lo) * 0.8))
    for v, a, _ in ranges:
        v.currentValue = a
    time.sleep(0.3)
    for sweep in range(sweeps):
        for i in range(1, steps + 1):
            f = i / steps if sweep % 2 == 0 else 1 - i / steps
            for v, a, b in ranges:
                v.currentValue = a + (b - a) * f
            time.sleep(step_s)


def measure(label, bars):
    time.sleep(1.5)
    offset = log_size()
    g0, t0 = gpu_ns(proc.pid), time.time()
    if bars:
        pan(bars)
    else:
        time.sleep(4.0)
    time.sleep(0.5)
    g1, t1 = gpu_ns(proc.pid), time.time()
    text = log_since(offset)
    submit = [float(m) for m in re.findall(r"gpu_draw_submit_ms=([\d.]+)", text)]
    present = [float(m) for m in re.findall(r"frame_present_after_paint_ms=([\d.]+)", text)]
    q2p = [float(m) for m in re.findall(r"queue_to_after_paint_ms=([\d.]+)", text)]
    views = re.findall(r"PIC_EDIT_GPU view [^\n]*", text)
    med = lambda v: sorted(v)[len(v) // 2] if v else float("nan")
    p95 = lambda v: sorted(v)[min(len(v) - 1, int(len(v) * 0.95))] if v else float("nan")
    frames = len(submit)
    gpu_ms = (g1 - g0) / 1e6
    row = (f"{label}: bars={len(bars)} frames={frames} views={len(views)} wall_s={t1 - t0:.2f} "
           f"gpu_total_ms={gpu_ms:.1f} gpu_per_frame_ms={(gpu_ms / frames) if frames else float('nan'):.3f} "
           f"submit_med={med(submit):.3f} submit_p95={p95(submit):.3f} "
           f"present_med={med(present):.3f} q2p_med={med(q2p):.3f} q2p_p95={p95(q2p):.3f}")
    print(row, flush=True)
    if views:
        print("   first view:", views[0], flush=True)
    with open(os.path.join(OUT, f"{label}.log"), "w") as f:
        f.write(text)
    return row


def start():
    global proc
    home = tempfile.mkdtemp(prefix="home-", dir=OUT)
    real_home = pwd.getpwuid(os.getuid()).pw_dir
    env = dict(os.environ, HOME=home, XDG_CONFIG_HOME=f"{home}/.config",
               XDG_DATA_HOME=f"{home}/.local/share", XDG_CACHE_HOME=f"{home}/.cache",
               XDG_STATE_HOME=f"{home}/.local/state", RUSTUP_HOME=f"{real_home}/.rustup",
               CARGO_HOME=f"{real_home}/.cargo", PICASA_TRACE="1")
    logf = open(LOG, "w")
    proc = subprocess.Popen([f"{REPO}/target/debug/pic-rs", PHOTO], cwd=REPO, env=env,
                            stdout=logf, stderr=subprocess.STDOUT)
    for _ in range(150):
        if proc.poll() is not None:
            sys.exit(f"app exited early, see {LOG}")
        if app_node() is not None and nodes(pyatspi.ROLE_PUSH_BUTTON, "Edit"):
            break
        time.sleep(0.2)
    else:
        sys.exit("no Edit button")
    time.sleep(1.5)
    offset = log_size()
    press("Edit")
    if not wait_log(r"renderer=gpu status=presented", offset, 60):
        sys.exit("editor GPU frame never presented")
    time.sleep(2.0)


def run_measure(one_to_one_button):
    results = [measure("fit_clarity_off", canvas_scrollbars())]
    print("clarity ->", set_slider("Clarity", 0.6), flush=True)
    results.append(measure("fit_clarity_on", canvas_scrollbars()))
    set_slider("Clarity", 0.0)
    time.sleep(1.0)
    print("zoom ->", set_slider("Edit zoom — left: Fit, middle: 100%, right: 200%", 50.0), flush=True)
    time.sleep(3.0)
    bars = canvas_scrollbars()
    print("1:1 scrollbars:", [(b.queryValue().minimumValue, b.queryValue().maximumValue) for b in bars], flush=True)
    results.append(measure("one_to_one_clarity_off", bars))
    print("clarity ->", set_slider("Clarity", 0.6), flush=True)
    results.append(measure("one_to_one_clarity_on", bars))
    set_slider("Clarity", 0.0)
    results.append(measure("one_to_one_clarity_off_again", bars))
    set_slider("Clarity", 0.6)
    results.append(measure("one_to_one_clarity_on_again", bars))
    with open(os.path.join(OUT, "summary.txt"), "w") as f:
        f.write("\n".join(results) + "\n")


try:
    start()
    if MODE == "dump":
        dump()
    else:
        run_measure(MODE.split("=", 1)[1] if MODE.startswith("measure=") else "1:1")
finally:
    if proc is not None:
        proc.terminate()
        try:
            proc.wait(10)
        except subprocess.TimeoutExpired:
            proc.kill()
