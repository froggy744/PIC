import re, sys, glob, os, statistics as st
# Splits PIC_SCROLL_FRAME lines by PIC_SCROLL_BENCH phase; reports fps and late frames.
rows = []
for path in sorted(glob.glob(sys.argv[1] + '/*.log')):
    name = os.path.basename(path)[:-4]
    phase = None; data = {}; layout = '?'; src = '?'
    for line in open(path, errors='replace'):
        m = re.search(r'PIC_SCROLL_BENCH phase=(\w+)', line)
        if m:
            phase = m.group(1); continue
        m = re.search(r'PIC_SCROLL_FRAME source=(\w+) layout=(\w+).*interval_ms=([\d.]+)', line)
        if m and phase in ('cold', 'warm', 'cold2'):
            src, layout = m.group(1), m.group(2)
            data.setdefault(phase, []).append(float(m.group(3)))
    skipped = 'skipped' if phase == 'skipped' else ''
    for ph in ('cold', 'warm', 'cold2'):
        iv = data.get(ph, [])
        if not iv:
            rows.append((name, src, layout, ph, 0, 0, 0, 0, 0, 0, skipped or 'no frames')); continue
        total = sum(iv)
        fps = len(iv) / total * 1000
        # refresh period estimate: median of intervals
        med = st.median(iv)
        late = sum(1 for x in iv if x > med * 1.5) / len(iv) * 100
        p95 = sorted(iv)[int(len(iv) * .95) - 1]
        worst = max(iv)
        big = sum(1 for x in iv if x > 50)
        rows.append((name, src, layout, ph, len(iv), fps, med, late, p95, worst, big))
print(f"{'run':28} {'src':6} {'layout':9} {'phase':5} {'frames':>6} {'fps':>6} {'med':>5} {'late%':>6} {'p95':>6} {'worst':>6} {'>50ms':>5}")
for r in rows:
    if isinstance(r[-1], str):
        print(f"{r[0]:28} {r[1]:6} {r[2]:9} {r[3]:5} {r[-1]}"); continue
    print(f"{r[0]:28} {r[1]:6} {r[2]:9} {r[3]:5} {r[4]:6} {r[5]:6.1f} {r[6]:5.1f} {r[7]:6.1f} {r[8]:6.1f} {r[9]:6.1f} {r[10]:5}")
