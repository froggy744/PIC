"""Candidate 84 live measurement driver (scratch, not committed).

Runs PIC (`cargo run`, debug) on the owner's Wayland desktop with a private
HOME/XDG library, timestamps every stderr line on arrival, samples per-thread
CPU, RSS/HWM, GPU busy and the process's DRM engine time, and pings the GTK
main loop through AT-SPI D-Bus (the app answers those on its main context).
Never injects input: AT-SPI actions and values only.
"""
import json
import os
import pwd
import re
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib  # noqa: E402

REPO = Path("/home/peet/PIC")
ROOT = Path(__file__).resolve().parent
REAL_HOME = pwd.getpwuid(os.getuid()).pw_dir


class Run:
    def __init__(self, name, home=None):
        self.dir = ROOT / "runs" / name
        self.dir.mkdir(parents=True, exist_ok=True)
        self.home = Path(home) if home else ROOT / "home"
        self.lines = []  # (t, text)
        self.lock = threading.Lock()
        self.samples = []
        self.pings = []
        self.marks = []  # (t, label)
        self.stop = threading.Event()
        self.proc = None
        self.pid = None
        self.t0 = time.monotonic()

    # -- process -------------------------------------------------------
    def env(self):
        env = dict(os.environ)
        h = self.home
        env.update(
            HOME=str(h),
            XDG_CONFIG_HOME=str(h / ".config"),
            XDG_DATA_HOME=str(h / ".local/share"),
            XDG_CACHE_HOME=str(h / ".cache"),
            XDG_STATE_HOME=str(h / ".local/state"),
            RUSTUP_HOME=os.environ.get("RUSTUP_HOME", f"{REAL_HOME}/.rustup"),
            CARGO_HOME=os.environ.get("CARGO_HOME", f"{REAL_HOME}/.cargo"),
            PICASA_TRACE="1",
            NO_AT_BRIDGE="0",
            GDK_DEBUG="no-portals",
        )
        env.update(getattr(self, "env_extra", {}))
        for d in (".config", ".local/share", ".cache", ".local/state", "Pictures"):
            (h / d).mkdir(parents=True, exist_ok=True)
        return env

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.quit()

    def start(self, timeout=240):
        cargo = f"{REAL_HOME}/.cargo/bin/cargo"
        self.proc = subprocess.Popen(
            [os.environ["PIC_C84_BIN"]] if os.environ.get("PIC_C84_BIN") else [cargo, "run", "--locked", "-q"],
            cwd=os.environ.get("PIC_C84_CWD", REPO),
            env=self.env(),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
            start_new_session=True,
        )
        threading.Thread(target=self._read, daemon=True).start()
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if self.proc.poll() is not None:
                raise RuntimeError("cargo run exited: " + self.tail(30))
            self.pid = self._find_pid()
            if self.pid and self.app():
                break
            time.sleep(0.5)
        else:
            raise RuntimeError("PIC window did not appear: " + self.tail(30))
        threading.Thread(target=self._sample, daemon=True).start()
        threading.Thread(target=self._ping, daemon=True).start()
        self.syscalls = []
        if os.environ.get("C84_SYSCALL"):
            threading.Thread(target=self._syscall, daemon=True).start()
        self.mark("started")

    def _find_pid(self):
        want = f"XDG_DATA_HOME={self.home / '.local/share'}".encode()
        for p in Path("/proc").iterdir():
            if not p.name.isdigit():
                continue
            try:
                if (p / "comm").read_text().strip() != "pic-rs":
                    continue
                if want in (p / "environ").read_bytes().split(b"\0"):
                    return int(p.name)
            except OSError:
                continue
        return None

    def quit(self):
        self.mark("quit")
        self.stop.set()
        if self.pid:
            try:
                os.kill(self.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
        try:
            self.proc.wait(timeout=20)
        except subprocess.TimeoutExpired:
            os.killpg(self.proc.pid, signal.SIGKILL)
        self.save()

    def _read(self):
        for line in self.proc.stderr:
            with self.lock:
                self.lines.append((time.monotonic() - self.t0, line.rstrip("\n")))

    def tail(self, n=20):
        with self.lock:
            return "\n".join(l for _, l in self.lines[-n:])

    def mark(self, label):
        self.marks.append((time.monotonic() - self.t0, label))

    def now(self):
        return time.monotonic() - self.t0

    def wait_line(self, pattern, after, timeout=30):
        rx = re.compile(pattern)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            with self.lock:
                for t, l in self.lines:
                    if t >= after and rx.search(l):
                        return t, l
            time.sleep(0.005)
        return None

    def lines_since(self, after, pattern=None):
        rx = re.compile(pattern) if pattern else None
        with self.lock:
            return [(t, l) for t, l in self.lines if t >= after and (rx is None or rx.search(l))]

    # -- sampling ------------------------------------------------------
    def _sample(self):
        tick = os.sysconf("SC_CLK_TCK")
        gpu_busy = next(iter(Path("/sys/class/drm").glob("card*/device/gpu_busy_percent")), None)
        while not self.stop.is_set() and self.pid:
            t = self.now()
            threads = {}
            try:
                for task in Path(f"/proc/{self.pid}/task").iterdir():
                    try:
                        stat = (task / "stat").read_text()
                        comm = stat[stat.index("(") + 1 : stat.rindex(")")]
                        fields = stat[stat.rindex(")") + 2 :].split()
                        try:
                            run_ns, wait_ns, _ = (task / "schedstat").read_text().split()
                        except (OSError, ValueError):
                            run_ns, wait_ns = 0, 0
                        st = (task / "status").read_text()
                        vol = int(re.search(r"voluntary_ctxt_switches:\s+(\d+)", st).group(1))
                        nonvol = int(re.search(r"nonvoluntary_ctxt_switches:\s+(\d+)", st).group(1))
                        threads[task.name] = (comm, (int(fields[11]) + int(fields[12])) / tick, fields[0],
                                              int(run_ns), int(wait_ns), vol, nonvol, int(fields[7]))
                    except (OSError, ValueError):
                        pass
                status = Path(f"/proc/{self.pid}/status").read_text()
                rss = int(re.search(r"VmRSS:\s+(\d+)", status).group(1)) // 1024
                hwm = int(re.search(r"VmHWM:\s+(\d+)", status).group(1)) // 1024
                self._n = getattr(self, "_n", 0) + 1
                if self._n % 10 == 0:
                    roll = Path(f"/proc/{self.pid}/smaps_rollup").read_text()
                    self.pss = int(re.search(r"^Pss:\s+(\d+)", roll, re.M).group(1)) // 1024
                    self.pss_anon = int(re.search(r"^Pss_Anon:\s+(\d+)", roll, re.M).group(1)) // 1024
                gfx = 0
                vram = 0
                seen = set()
                for fd in Path(f"/proc/{self.pid}/fdinfo").iterdir():
                    try:
                        info = fd.read_text()
                    except OSError:
                        continue
                    m = re.search(r"drm-client-id:\s+(\d+)", info)
                    if not m or m.group(1) in seen:
                        continue
                    seen.add(m.group(1))
                    g = re.search(r"drm-engine-gfx:\s+(\d+)", info)
                    v = re.search(r"drm-memory-vram:\s+(\d+)", info)
                    gfx += int(g.group(1)) if g else 0
                    vram += int(v.group(1)) if v else 0
                busy = int(gpu_busy.read_text()) if gpu_busy else -1
            except (OSError, AttributeError):
                break
            loadavg = Path("/proc/loadavg").read_text().split()
            self.samples.append(
                {"t": t, "running": int(loadavg[3].split("/")[0]), "threads": threads, "rss": rss, "hwm": hwm, "pss": getattr(self, "pss", 0), "pss_anon": getattr(self, "pss_anon", 0), "gfx_ns": gfx, "vram_kib": vram, "gpu_busy": busy}
            )
            time.sleep(0.1)

    def _ping(self):
        """Round trip of a D-Bus call the app answers on its GTK main loop."""
        address = Gio.bus_get_sync(Gio.BusType.SESSION).call_sync(
            "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus", "GetAddress", None,
            GLib.VariantType("(s)"), 0, 2000, None).unpack()[0]
        conn = Gio.DBusConnection.new_for_address_sync(
            address,
            Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,
            None, None)
        bus = self._app_bus_name(conn)
        while not self.stop.is_set():
            t = self.now()
            start = time.monotonic()
            try:
                conn.call_sync(bus, "/org/a11y/atspi/accessible/root", "org.freedesktop.DBus.Properties", "Get",
                               GLib.Variant("(ss)", ("org.a11y.atspi.Accessible", "ChildCount")),
                               None, 0, 10000, None)
                self.pings.append((t, (time.monotonic() - start) * 1000))
            except GLib.Error:
                self.pings.append((t, -1.0))
            time.sleep(0.02)

    def _app_bus_name(self, conn):
        reply = conn.call_sync("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root",
                               "org.a11y.atspi.Accessible", "GetChildren", None, None, 0, 5000, None).unpack()[0]
        for bus, path in reply:
            try:
                pid = conn.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                                     "GetConnectionUnixProcessID", GLib.Variant("(s)", (bus,)), None, 0, 2000,
                                     None).unpack()[0]
            except GLib.Error:
                continue
            if pid == self.pid:
                return bus
        raise RuntimeError("PIC not on the AT-SPI bus")

    # -- AT-SPI --------------------------------------------------------
    def app(self):
        desktop = Atspi.get_desktop(0)
        for i in range(desktop.get_child_count()):
            a = desktop.get_child_at_index(i)
            try:
                if a and a.get_process_id() == self.pid:
                    return a
            except GLib.Error:
                continue
        return None

    def _syscall(self):
        path = Path(f"/proc/{self.pid}/task/{self.pid}/syscall")
        while not self.stop.is_set():
            try:
                self.syscalls.append((self.now(), path.read_text().split()[0]))
            except (OSError, IndexError):
                pass
            time.sleep(0.005)

    def save(self):
        with self.lock:
            (self.dir / "log.txt").write_text("\n".join(f"{t:.4f}\t{l}" for t, l in self.lines))
        (self.dir / "marks.json").write_text(json.dumps(self.marks))
        (self.dir / "pings.json").write_text(json.dumps(self.pings))
        (self.dir / "samples.json").write_text(json.dumps(self.samples))
        (self.dir / "syscalls.json").write_text(json.dumps(getattr(self, "syscalls", [])))


def walk(node, depth=0, out=None, limit=4000):
    out = [] if out is None else out
    if node is None or len(out) > limit:
        return out
    try:
        role = node.get_role_name()
        name = node.get_name()
        n = node.get_child_count()
    except GLib.Error:
        return out
    out.append((depth, role, name, node))
    for i in range(n):
        try:
            walk(node.get_child_at_index(i), depth + 1, out, limit)
        except GLib.Error:
            pass
    return out


def find(root, role=None, name=None, contains=None, showing=False):
    for _, r, n, node in walk(root):
        if role and r != role:
            continue
        if name is not None and n != name:
            continue
        if contains and contains not in (n or ""):
            continue
        if showing:
            try:
                states = node.get_state_set()
                if not states.contains(Atspi.StateType.SHOWING):
                    continue
            except GLib.Error:
                continue
        return node
    return None


def click(node, action=None):
    a = node.get_action_iface()
    if a is None:
        raise RuntimeError(f"no action on {node.get_role_name()} {node.get_name()}")
    names = [a.get_action_name(i) for i in range(a.get_n_actions())]
    index = names.index(action) if action in names else 0
    return a.do_action(index)


def set_value(node, value):
    return node.get_value_iface().set_current_value(value)


def find_desc(root, text, role=None):
    for _, r, n, node in walk(root):
        if role and r != role:
            continue
        try:
            if text in (node.get_description() or ""):
                return node
        except GLib.Error:
            pass
    return None
