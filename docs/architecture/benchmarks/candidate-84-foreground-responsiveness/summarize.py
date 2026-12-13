import json, sys, re, statistics as st
from pathlib import Path
from collections import Counter, defaultdict
import analyze

R = Path("runs")


def load(name):
    d = R / name
    marks = json.loads((d / "marks.json").read_text())
    samples = json.loads((d / "samples.json").read_text())
    pings = json.loads((d / "pings.json").read_text())
    lines = []
    for l in (d / "log.txt").read_text(errors="replace").splitlines():
        t, _, rest = l.partition("\t")
        try:
            lines.append((float(t), rest))
        except ValueError:
            pass
    return marks, samples, pings, lines


def mark(marks, prefix):
    return next((t for t, l in marks if l.startswith(prefix)), None)


def mval(marks, prefix):
    l = next((l for t, l in marks if l.startswith(prefix)), None)
    return l.split("=", 1)[1] if l else None


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, int(round(p / 100 * (len(xs) - 1))))] if xs else None


def group(comm, tid, main):
    if tid == main:
        return "MAIN"
    if comm.startswith("pic-bg-wide"):
        return "wide"
    if comm.startswith("pic-bg-narrow"):
        return "narrow"
    if comm.startswith("pic-bg-"):
        return "bg"
    return "other"


def at(samples, t, after=False):
    if after:
        return next((s for s in samples if s["t"] >= t), samples[-1])
    prev = samples[0]
    for s in samples:
        if s["t"] > t:
            break
        prev = s
    return prev


def stalls(name, threshold=100):
    marks, samples, pings, lines = load(name)
    main = str(min(int(k) for k in samples[0]["threads"]))
    windows = list(zip([t for t, l in marks if l == "sweep_start"], [t for t, l in marks if l == "sweep_end"]))
    res = []
    for t, lat in pings:
        if lat < threshold or not any(a <= t <= b for a, b in windows):
            continue
        a, b = at(samples, t), at(samples, t + lat / 1000, after=True)
        ma, mb = a["threads"].get(main), b["threads"].get(main)
        if not ma or not mb:
            continue
        wall = (b["t"] - a["t"]) * 1000
        run = (mb[3] - ma[3]) / 1e6
        wait = (mb[4] - ma[4]) / 1e6
        prefixes = Counter(" ".join(l.split()[:2])[:40] for tt, l in lines if t <= tt <= t + lat / 1000)
        res.append(dict(t=round(t, 2), lat=round(lat), wall=round(wall), run=round(run), wait=round(wait),
                        blocked=round(wall - run - wait), vol=mb[5] - ma[5], invol=mb[6] - ma[6],
                        minflt=(mb[7] - ma[7]) if len(mb) > 7 else None, running=b["running"],
                        rss=b["rss"], lines=prefixes.most_common(4)))
    return res


def transition(name):
    marks, samples, pings, lines = load(name)
    main = str(min(int(k) for k in samples[0]["threads"]))
    opens = [(t, l) for t, l in marks if l.startswith("editor_cycle_open") or l.startswith("editor_cycle_closed")]
    end = mark(marks, "load_end_seen") or samples[-1]["t"]
    edges = [(mark(marks, "export_start"), "before_first_open")] + opens + [(end, "end")]
    out = []
    for (t0, label), (t1, _) in zip(edges, edges[1:]):
        win = [s for s in samples if t0 <= s["t"] < t1]
        if len(win) < 2:
            continue
        running = defaultdict(list)
        for s in win:
            c = Counter(group(v[0], tid, main) for tid, v in s["threads"].items() if v[2] == "R")
            for g in ("wide", "narrow", "bg", "other", "MAIN"):
                running[g].append(c[g])
        a, b = win[0], win[-1]
        cpu = Counter()
        for tid, v in b["threads"].items():
            if tid in a["threads"]:
                cpu[group(v[0], tid, main)] += v[1] - a["threads"][tid][1]
        wall = b["t"] - a["t"]
        out.append(dict(window=label, secs=round(t1 - t0, 1),
                        mean_R={g: round(st.mean(x), 1) for g, x in running.items()},
                        max_R={g: max(x) for g, x in running.items()},
                        cpu_pct={g: round(100 * c / wall) for g, c in cpu.items()},
                        sys_running_mean=round(st.mean(s["running"] for s in win), 1)))
    return out


def family(prefix):
    rows = []
    for d in sorted(R.glob(prefix + "-[0-9]")):
        o = analyze.analyze(str(d))
        marks, samples, pings, lines = load(d.name)
        settled = mark(marks, "settled")
        s_settled = at(samples, settled) if settled else samples[-1]
        rows.append(dict(run=d.name, editor_open=o.get("editor_open_ms"), slider=o.get("slider_set_to_paint_ms"),
                         ping_sweep=o.get("mainloop_ping_ms_sweep"), ping_load=o.get("mainloop_ping_ms_load"),
                         wall=o.get("export_files_wall_s"), rss_max=o.get("rss_mb_max"), hwm=o.get("hwm_mb"),
                         rss_settled=s_settled["rss"], pss_settled=s_settled.get("pss"),
                         pss_max=max(s.get("pss", 0) for s in samples)))
    return rows


if __name__ == "__main__":
    for b in ("main", "84"):
        for f in ("idle-editor", "export-none", "export-editor"):
            print(f"== {b} {f}")
            for row in family(f"r-{b}-{f}"):
                print(" ", {k: v for k, v in row.items() if v not in (None, "n=0")})
    for b in ("main", "84"):
        print(f"== {b} transition")
        try:
            for w in transition(f"r-{b}-transition"):
                print(" ", w)
        except Exception as e:
            print("  ", e)
        for j in ("join-idle", "join-export"):
            try:
                m = load(f"r-{b}-{j}")[0]
                print(f"== {b} {j} viewer_open_ms", mval(m, "viewer_open_ms"))
            except Exception as e:
                print(f"== {b} {j}", e)
        try:
            marks, samples, _, _ = load(f"r-{b}-repeat")
            print(f"== {b} repeat", [(l, at(samples, t)["rss"], at(samples, t).get("pss")) for t, l in marks if l.startswith(("load_start", "export_settled"))],
                  "hwm", samples[-1]["hwm"])
        except Exception as e:
            print(f"== {b} repeat", e)
    try:
        print("== arena2", family("r-84-arena2-export-none") or [ (lambda o: (o["export_files_wall_s"], o["rss_mb_max"], o["rss_mb_settled"]))(analyze.analyze("runs/r-84-arena2-export-none")) ])
    except Exception as e:
        print("== arena2", e)
    for b in ("main", "84"):
        allst = [s for rep in range(3) for s in (stalls(f"r-{b}-export-editor-{rep}") if (R / f"r-{b}-export-editor-{rep}").exists() else [])]
        print(f"== {b} stalls >100ms during sweeps: n={len(allst)}")
        if allst:
            tot = {k: sum(s[k] for s in allst) for k in ("wall", "run", "wait", "blocked")}
            print("   totals", tot, "minflt", sum(s["minflt"] or 0 for s in allst))
            for s in sorted(allst, key=lambda s: -s["lat"])[:6]:
                print("  ", s)
