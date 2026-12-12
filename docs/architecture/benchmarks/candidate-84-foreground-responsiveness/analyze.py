"""Summarise one candidate 84 run directory."""
import json
import re
import sys
from collections import defaultdict
from pathlib import Path


def pct(values, q):
    if not values:
        return None
    v = sorted(values)
    return v[min(len(v) - 1, int(round(q / 100 * (len(v) - 1))))]


def dist(values):
    if not values:
        return "n=0"
    return (f"n={len(values)} p50={pct(values, 50):.1f} p95={pct(values, 95):.1f} "
            f"p99={pct(values, 99):.1f} max={max(values):.1f}")


def mark(marks, prefix):
    for t, label in marks:
        if label.startswith(prefix):
            return t
    return None


def thread_group(comm):
    comm = re.sub(r"\d+$", "#", comm)
    return comm


def analyze(run_dir):
    d = Path(run_dir)
    lines = []
    for raw in (d / "log.txt").read_text().splitlines():
        t, _, text = raw.partition("\t")
        lines.append((float(t), text))
    marks = json.loads((d / "marks.json").read_text())
    pings = json.loads((d / "pings.json").read_text())
    samples = json.loads((d / "samples.json").read_text())
    result = json.loads((d / "result.json").read_text()) if (d / "result.json").exists() else {}
    out = {"run": d.name}
    load_start, sweep_start = mark(marks, "load_start"), mark(marks, "sweep_start")
    sweep_end = max((t for t, l in marks if l == "sweep_end"), default=None)
    viewer_open, viewer_end = mark(marks, "viewer_open"), mark(marks, "viewer_end")
    probes_done, settled = mark(marks, "probes_done"), mark(marks, "settled")
    opened = mark(marks, "editor_open_ms")
    out["editor_open_ms"] = next((l.split("=")[1] for _, l in marks if l.startswith("editor_open_ms")), None)

    # Slider: set -> next frame painted after it.
    paints = [t for t, l in lines if "PIC_EDIT_GPU frame_present_after_paint" in l]
    sets = result.get("sweep", {}).get("sets", [])
    ext = []
    for ts in sets:
        nxt = next((p for p in paints if p > ts), None)
        if nxt is not None:
            ext.append((nxt - ts) * 1000)
    internal = [float(re.search(r"queue_to_after_paint_ms=([\d.]+)", l).group(1))
                for t, l in lines if sweep_start and sweep_start <= t <= sweep_end and "queue_to_after_paint_ms" in l]
    out["slider_set_to_paint_ms"] = dist(ext)
    out["slider_queue_to_paint_ms"] = dist(internal)
    out["slider_paints"] = sum(1 for p in paints if sweep_start and sweep_start <= p <= sweep_end)
    out["slider_sets"] = len(sets)

    # Viewer navigation.
    nav = []
    nav_src = []
    sources = defaultdict(int)
    for t, l in lines:
        if viewer_open and viewer_open <= t <= (viewer_end or 1e9) and "display_done" in l and "navigation_ms=" in l:
            m = re.search(r"navigation_ms=(\d+)", l)
            s = re.search(r"source=(\S+)", l)
            nav.append(float(m.group(1)))
            nav_src.append((float(m.group(1)), s.group(1) if s else "?"))
            sources[s.group(1) if s else "?"] += 1
    out["viewer_navigation_ms"] = dist(nav[1:])  # first is the open
    out["viewer_navigation_decode_ms"] = dist([v for v, src in nav_src[1:] if src == "decode"])
    out["viewer_navigation_cached_ms"] = dist([v for v, src in nav_src[1:] if src != "decode"])
    out["viewer_sources"] = dict(sources)

    # Main-loop pings.
    def ping_window(a, b):
        return [p for t, p in pings if a is not None and b is not None and a <= t <= b and p >= 0]
    for label, a, b in (("load", load_start, probes_done), ("sweep", sweep_start, sweep_end),
                        ("viewer", viewer_open, viewer_end)):
        w = ping_window(a, b)
        out[f"mainloop_ping_ms_{label}"] = dist(w) + (f" >50ms={sum(p > 50 for p in w)} >100ms={sum(p > 100 for p in w)}" if w else "")

    worst = sorted([(p, t) for t, p in pings if p >= 0], reverse=True)[:5]
    out["worst_pings"] = [(round(p), round(t, 1), next((lb for tm, lb in reversed(marks) if tm <= t), "")) for p, t in worst]

    # CPU per thread group over the load window, GPU, memory.
    def at(t):
        return min(samples, key=lambda s: abs(s["t"] - t)) if samples else None
    if samples and load_start and probes_done:
        a, b = at(load_start), at(probes_done)
        wall = b["t"] - a["t"]
        groups = defaultdict(float)
        main = 0.0
        pid_tid = None
        main_tid = min(b["threads"], key=int)
        busy_threads = 0
        for tid, (comm, cpu, state, *_) in b["threads"].items():
            before = a["threads"].get(tid, (comm, 0.0, ""))[1] if tid in a["threads"] else 0.0
            delta = cpu - before
            if delta / wall > 0.2:
                busy_threads += 1
            groups["MAIN(gtk)" if tid == main_tid else thread_group(comm)] += delta
        out["threads_over_20pct"] = busy_threads
        total = sum(groups.values())
        out["cpu_total_pct"] = round(100 * total / wall)
        out["cpu_top_groups_pct"] = {k: round(100 * v / wall) for k, v in sorted(groups.items(), key=lambda kv: -kv[1])[:6]}
        out["threads_at_peak"] = max(len(s["threads"]) for s in samples)
        window = [s for s in samples if a["t"] <= s["t"] <= b["t"]]
        busy = [s["gpu_busy"] for s in window if s["gpu_busy"] >= 0]
        out["gpu_busy_pct_mean_max"] = (round(sum(busy) / len(busy)), max(busy)) if busy else None
        out["pic_gfx_engine_pct"] = round(100 * (b["gfx_ns"] - a["gfx_ns"]) / 1e9 / wall, 1)
        out["vram_mib_max"] = round(max(s["vram_kib"] for s in window) / 1024)
        out["rss_mb_max"] = max(s["rss"] for s in window)
        out["hwm_mb"] = samples[-1]["hwm"]
        end = at(settled) if settled else samples[-1]
        out["rss_mb_settled"] = end["rss"]
        out["rss_mb_before_load"] = a["rss"]

    # Run-queue wait of the main thread and the GL driver threads in the sweep windows.
    if samples and len(samples[0]["threads"].get(min(samples[0]["threads"], key=int), ())) > 3:
        windows = [(t, "sweep_start") for t, l in marks if l == "sweep_start"]
        ends = [t for t, l in marks if l == "sweep_end"]
        agg = defaultdict(lambda: [0, 0, 0, 0, 0.0])
        for (s0, _), e0 in zip(windows, ends):
            a, b = at(s0), at(e0)
            main_tid = min(b["threads"], key=int)
            for tid, vals in b["threads"].items():
                if tid not in a["threads"] or len(vals) < 7:
                    continue
                prev = a["threads"][tid]
                name = "MAIN(gtk)" if tid == main_tid else thread_group(vals[0])
                g = agg[name]
                g[0] += vals[3] - prev[3]
                g[1] += vals[4] - prev[4]
                g[2] += vals[5] - prev[5]
                g[3] += vals[6] - prev[6]
                g[4] += b["t"] - a["t"]
        rows = {}
        for name, (run_ns, wait_ns, vol, nonvol, wall) in agg.items():
            if name in ("MAIN(gtk)",) or name.startswith("pic-rs:") or run_ns > 0.05e9:
                rows[name] = {"run_ms": round(run_ns / 1e6), "runqueue_wait_ms": round(wait_ns / 1e6),
                              "vol_cs": vol, "invol_cs": nonvol}
        out["sweep_sched"] = rows
        sweep_samples = [s for s in samples for (s0, _), e0 in zip(windows, ends) if s0 <= s["t"] <= e0]
        if sweep_samples:
            out["procs_running_mean_sweep"] = round(sum(s["running"] for s in sweep_samples) / len(sweep_samples), 1)

    # Background throughput.
    exp = [(t, l) for t, l in lines if re.search(r"PIC_EXPORT|export_job|\[export\]", l)]
    out["export_lines"] = len(exp)
    publish = [t for t, l in lines if "PIC_EXPORT stage=publish" in l]
    start = next((t for t, l in marks if l.startswith(("export_start", "print_start", "refresh_start"))), None)
    if publish and start:
        out["export_files_wall_s"] = (len(publish), round(publish[-1] - start, 1))
    pd = mark(marks, "print_dialog")
    if pd and start:
        out["print_prepare_wall_s"] = round(pd - start, 1)
    return out


if __name__ == "__main__":
    for run in sys.argv[1:]:
        print(json.dumps(analyze(run), indent=1))
