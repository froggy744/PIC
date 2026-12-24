#!/usr/bin/env python3
"""Build a PIC promo video project (footage cut, index.html, synth.py) from a spec.

usage: python3 -I make_project.py SPEC.json
SPEC keys:
  name      project name, e.g. "collage" (output: /home/peet/PIC-marketing/<name>/)
  take      path to the raw take (x11grab MP4)
  bigword   the drifting outline word, e.g. "PIC · COLLAGE · PIC · COLLAGE"
  intro     optional title screen: {"title": [[word, highlight?], ...], "wall": folder of screenshots}
  segments  [[from_s, to_s, speed], ...]  times in the take
  scenes    one per caption: {"seg": [first, last] segment indexes, "kicker", "new": bool,
            "title": [[word, highlight?], ...], "chips": [[html, at_offset_s], ...],
            "zoom": [scale, x%, y%]  optional: enlarge the footage inside the window; x/y is the
                    point of the footage put at the window's top left (default [1, 0, 0])}
Scene times, music constants and sound-effect times follow from the segment lengths.
Style: see VIDEO-GUIDE.md. The window moves, captions and outro match the immersive project.
"""
import json, os, re, shutil, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
spec = json.load(open(sys.argv[1]))
name = spec["name"]
out = f"/home/peet/PIC-marketing/{name}"
os.makedirs(f"{out}/assets", exist_ok=True)

# ---- assets: fonts, logo, project files from the immersive project ----
for f in ("InterDisplay-BlackItalic.ttf", "Inter-ExtraBold.ttf", "logo.png"):
    shutil.copy(f"/home/peet/PIC-marketing/immersive/assets/{f}", f"{out}/assets/{f}")
shutil.copy(f"{HERE}/immersive/hyperframes.json", out)
pkg = open(f"{HERE}/immersive/package.json").read().replace("pic-immersive", f"pic-{name}")
open(f"{out}/package.json", "w").write(pkg)
json.dump({"id": f"pic-{name}", "name": f"pic-{name}", "createdAt": "2026-12-18T18:00:00.000Z"}, open(f"{out}/meta.json", "w"))

# ---- footage ----
segs = spec["segments"]
lens = [round((b - a) / s, 3) for a, b, s in segs]
starts = [round(sum(lens[:i]), 3) for i in range(len(lens))]
FOOT = round(sum(lens), 2)
parts = [f"[0:v]trim={a}:{b},setpts=(PTS-STARTPTS)/{s}[s{i}]" for i, (a, b, s) in enumerate(segs)]
graph = ";".join(parts) + ";" + "".join(f"[s{i}]" for i in range(len(segs))) + \
    f"concat=n={len(segs)}:v=1,fps=30,crop=1910:1070:5:5,scale=1920:1080[v]"
subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", spec["take"], "-filter_complex", graph, "-map", "[v]", "-an",
                "-c:v", "libx264", "-crf", "18", f"{out}/assets/app.mp4"], check=True)
subprocess.run(["ffmpeg", "-v", "error", "-y", "-sseof", "-0.2", "-i", f"{out}/assets/app.mp4", "-frames:v", "1", "-q:v", "3",
                f"{out}/assets/poster.jpg"], check=True)
FOOT = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0",
                             f"{out}/assets/app.mp4"], capture_output=True, text=True).stdout.strip())
FOOT = round(FOOT, 2)
# ---- optional title screen: a tilted wall of screenshots with a big title (as in the themes video) ----
intro = spec.get("intro")
T0 = 2.6 if intro else 0.0   # the footage starts here
OUT = round(T0 + FOOT + 0.02, 2)
DUR = round(OUT + 3.0, 2)

# ---- scenes ----
scenes = spec["scenes"]
st = []
for i, sc in enumerate(scenes):
    s = T0 if i == 0 else T0 + starts[sc["seg"][0]]
    e = OUT if i == len(scenes) - 1 else T0 + starts[scenes[i + 1]["seg"][0]]
    st.append((round(s, 2), round(e, 2)))

def esc(t): return t.replace("&", "&amp;").replace("<", "&lt;")
caps_html, caps_js, moves, pops = [], [], [], []
zoom = [1, 0, 0]
for i, (sc, (s, e)) in enumerate(zip(scenes, st)):
    words = "".join(f'<span class="w{" hl" if hl else ""}">{esc(w)}</span>' for w, hl in sc["title"])
    kick = ('<span class="new">New</span> ' if sc.get("new") else "") + esc(sc["kicker"])
    chips = "".join(f'<div class="chip" id="c{i}chip{j}">{html}</div>' for j, (html, _) in enumerate(sc.get("chips", [])))
    caps_html.append(f'''      <div class="cap clip" id="c{i}" data-start="{s}" data-duration="{round(e - s, 2)}" data-track-index="1">
        <div class="kick">{kick}</div>
        <h2 class="ttl"><span class="line">{words}</span></h2>
        {chips}
      </div>''')
    cs = s + (0.15 if i == 0 else 0.05)
    caps_js.append(f"      caption('c{i}', {round(cs, 2)}, {round(e if i < len(scenes) - 1 else OUT - 0.55, 2)});")
    pops.append(round(cs + 0.08, 2))
    ch = sc.get("chips", [])
    for j, (_, at) in enumerate(ch):
        t_in = round(s + at, 2)
        caps_js.append(f"      tl.from('#c{i}chip{j}', {{ y: 30, scale: .7, opacity: 0, duration: .45, ease: 'back.out(2.2)' }}, {t_in});")
        pops.append(t_in)
        if j < len(ch) - 1:   # a chip that is followed by another chip leaves first
            t_out = round(s + ch[j + 1][1] - 0.3, 2)
            caps_js.append(f"      tl.to('#c{i}chip{j}', {{ opacity: 0, x: -30, duration: .25, ease: 'power2.in' }}, {t_out});")
    # footage zoom inside the window, held until a scene asks for another
    z, zx, zy = sc.get("zoom", [1, 0, 0])
    if [z, zx, zy] != zoom:
        zoom = [z, zx, zy]
        moves.append(f"      tl.to('#zoom', {{ scale: {z}, xPercent: {round(-zx * z, 2)}, yPercent: {round(-zy * z, 2)}, duration: .9, ease: 'power3.inOut' }}, {round(s + 0.1, 2)});")
    # window: settle, then a slow lean (alternating sides); the last scene punches in
    side = -4 if i % 2 == 0 else 4
    if i > 0:
        moves.append(f"      tl.to('#win', {{ rotateY: 0, scale: 1.0, duration: .7, ease: 'power2.inOut' }}, {s});")
    lean_start = T0 + 1.0 if i == 0 else s + 0.75
    lean_end = (OUT - 0.25) if i == len(scenes) - 1 else e - 0.05
    if i == len(scenes) - 1:
        half = round((lean_end - lean_start) / 2, 2)
        moves.append(f"      tl.to('#win', {{ rotateY: {side}, duration: {half}, ease: 'sine.inOut' }}, {round(lean_start, 2)});")
        moves.append(f"      tl.to('#win', {{ rotateY: 0, scale: 1.06, y: 12, duration: {half}, ease: 'sine.inOut' }}, {round(lean_start + half, 2)});")
    else:
        moves.append(f"      tl.to('#win', {{ rotateY: {side}, duration: {round(lean_end - lean_start, 2)}, ease: 'sine.inOut' }}, {round(lean_start, 2)});")

intro_html = intro_js = ""
if intro:
    shutil.rmtree(f"{out}/assets/wall", ignore_errors=True)
    shutil.copytree(intro["wall"], f"{out}/assets/wall")
    pics = sorted(os.listdir(f"{out}/assets/wall"))
    # 6 columns x 6 rows; each repeat of the set is shifted so that equal pictures are not neighbours
    imgs = "".join(f'<img src="assets/wall/{pics[(k + 3 * (k // len(pics))) % len(pics)]}" alt="" style="width: 384px; height: 216px; border-radius: 10px; object-fit: cover" />' for k in range(36))
    words = "".join(f'<span class="w{' hl' if hl else ''}">{esc(w)}</span>' for w, hl in intro["title"])
    intro_html = f'''
      <div id="introwrap" class="clip" data-start="0" data-duration="{T0 + 0.1}" data-track-index="4" style="position: absolute; inset: 0; overflow: hidden; background: #0b0d12">
        <div id="wall" data-layout-ignore style="position: absolute; left: -120px; top: -80px; width: 2400px; display: grid; grid-template-columns: repeat(6, 384px); gap: 16px; transform: rotate(-8deg)">{imgs}</div>
        <div style="position: absolute; inset: 0; background: radial-gradient(60% 60% at 50% 50%, rgba(8,10,14,.84), rgba(8,10,14,.38))"></div>
        <div style="position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center">
          <img id="i-logo" src="assets/logo.png" alt="" style="height: 60px; margin-bottom: 34px" />
          <h2 class="ttl" id="i-title" style="margin: 0; font-size: 190px; letter-spacing: -.04em"><span class="line">{words}</span></h2>
        </div>
      </div>
'''
    intro_js = f"""
      // title screen: complete on the first frame, so it also works as the preview picture of a post
      tl.fromTo('#wall', {{ x: 0, y: 0 }}, {{ x: -260, y: -60, duration: {T0 + 0.1}, ease: 'none' }}, 0);
      tl.fromTo('#i-logo', {{ y: -10 }}, {{ y: 0, duration: .8, ease: E }}, 0);
      tl.fromTo('#i-title', {{ scale: 1.12 }}, {{ scale: 1, duration: 1.2, ease: 'expo.out' }}, 0);
      tl.fromTo('#i-title .hl', {{ '--u': 0 }}, {{ '--u': 1, duration: .4, ease: E }}, .5);
      tl.to('#introwrap', {{ opacity: 0, duration: .3 }}, {T0 - 0.25});
"""

scene_starts = [s for s, _ in st[1:]]
WIPE = round(OUT - 0.33, 2)
EXIT = round(OUT - 0.58, 2)
tpl = open(f"{HERE}/immersive/index.html").read()
head = tpl[:tpl.index('<body>')]
html = head + f'''<body>
    <div id="root" data-composition-id="main" data-start="0" data-duration="{DUR}" data-width="1920" data-height="1080">
      <div id="glow"></div>
      <div id="bigword" data-layout-ignore>{esc(spec["bigword"])}</div>

{chr(10).join(caps_html)}

      <div id="stage">
        <div id="win">
          <div id="zoom" style="position: absolute; inset: 0; transform-origin: 0 0">
            <video class="clip" id="app" data-start="{T0}" data-duration="{FOOT}" data-track-index="0" src="assets/app.mp4" muted playsinline></video>
          </div>
          <div id="shine"></div>
        </div>
      </div>

      <div id="outro" class="clip" data-start="{OUT}" data-duration="3.0" data-track-index="2">
        <img src="assets/logo.png" alt="" id="o-logo" />
        <h2 class="ttl"><span class="line"><span class="w">Rediscover</span><span class="w">your</span><span class="w hl">photography.</span></span></h2>
        <div class="tag" id="o-tag">FREE · OPEN SOURCE · MADE FOR LINUX</div>
        <div class="chip" id="o-chip">⬇️ github.com/<b>froggy744/PIC</b></div>
      </div>

{intro_html}
      <div id="wipe"></div>
      <audio id="music" data-start="0" data-duration="{DUR}" data-track-index="3" data-volume="1" src="assets/soundtrack.mp3"></audio>
    </div>

    <script>
      const tl = gsap.timeline({{ paused: true }});
      const E = 'power3.out';
      const T = {DUR};

      tl.fromTo('#bigword', {{ x: 0 }}, {{ x: -1800, duration: T, ease: 'none' }}, 0);
      tl.fromTo('#glow', {{ scale: .85, opacity: .6 }}, {{ scale: 1.1, opacity: 1, duration: T / 2, ease: 'sine.inOut', yoyo: true, repeat: 1 }}, 0);

      function caption(id, start, end) {{
        const s = '#' + id;
        tl.from(s + ' .kick', {{ clipPath: 'inset(0 100% 0 0)', duration: .35, ease: E }}, start);
        tl.from(s + ' .w', {{ yPercent: 115, rotate: 6, opacity: 0, duration: .5, stagger: .06, ease: 'back.out(1.8)' }}, start + .08);
        tl.fromTo(s + ' .hl', {{ '--u': 0 }}, {{ '--u': 1, duration: .35, ease: E }}, start + .55);
        tl.to(s + ' .w', {{ yPercent: -115, opacity: 0, duration: .25, stagger: .02, ease: 'power2.in' }}, end - .32);
        tl.to(s + ' .kick, ' + s + ' .chip', {{ opacity: 0, x: -30, duration: .25, ease: 'power2.in' }}, end - .3);
      }}
{chr(10).join(caps_js)}

      // window moves
      tl.set('#win', {{ transformPerspective: 2400 }}, 0);
      tl.from('#win', {{ y: 60, rotateX: 8, scale: .94, {"opacity: 0, " if intro else ""}duration: 1.0, ease: 'expo.out' }}, {T0});{intro_js}
{chr(10).join(moves)}
      tl.to('#win', {{ y: 900, rotateX: -18, scale: .85, opacity: 0, duration: .7, ease: 'expo.in' }}, {EXIT});

      tl.set('#shine', {{ xPercent: -120 }}, 0);
      {json.dumps(scene_starts)}.forEach((t, i) => tl.fromTo('#shine', {{ xPercent: -120 }}, {{ xPercent: 120, duration: .8, ease: 'power2.inOut', immediateRender: i === 0 }}, t));
      [{WIPE}].forEach((t, i) => tl.fromTo('#wipe', {{ x: -900 }}, {{ x: 2400, duration: .6, ease: 'power3.inOut', immediateRender: i === 0 }}, t));

      tl.from('#o-logo', {{ scale: .4, opacity: 0, duration: .7, ease: 'back.out(1.8)' }}, {round(OUT + .07, 2)});
      tl.from('#outro .w', {{ yPercent: 115, opacity: 0, duration: .55, stagger: .1, ease: 'back.out(1.8)' }}, {round(OUT + .32, 2)});
      tl.fromTo('#outro .hl', {{ '--u': 0 }}, {{ '--u': 1, duration: .4, ease: E }}, {round(OUT + .82, 2)});
      tl.from('#o-tag', {{ y: 30, scale: 1.2, opacity: 0, duration: .6, ease: E }}, {round(OUT + .42, 2)});
      tl.from('#o-chip', {{ y: 40, opacity: 0, scale: .7, duration: .5, ease: 'back.out(2.2)' }}, {round(OUT + .57, 2)});

      window.__timelines = window.__timelines || {{}};
      window.__timelines['main'] = tl;
      tl.seek(0);
    </script>
  </body>
</html>
'''
open(f"{out}/index.html", "w").write(html)

# ---- music: the immersive synth with this video's times ----
syn = open(f"{HERE}/immersive/synth.py").read()
DROP = T0 or scene_starts[0]
GOAL = scene_starts[1] if len(scene_starts) > 1 else DROP
whoosh = [(round(T0 - 0.3, 2) if intro else 0.05, 0)] + [(round(t - 0.05, 2), (-.5, .5, -.3, .3)[k % 4]) for k, t in enumerate(scene_starts)] + [(WIPE, 0)]
pops += [round(OUT + .32, 2), round(OUT + 1.12, 2)]
syn = re.sub(r"DUR=[0-9.]+;", f"DUR={DUR};", syn, count=1)
syn = re.sub(r"DROP=[0-9.]+; OUT=[0-9.]+", f"DROP={DROP}; OUT={OUT}", syn, count=1)
syn = re.sub(r"GOAL=[0-9.]+", f"GOAL={GOAL}", syn, count=1)
syn = re.sub(r"for t,p in \(\(.*?\)\): add\(whoosh\(\)", "for t,p in (" + ",".join(f"({t},{p})" for t, p in whoosh) + "): add(whoosh()", syn, count=1)
syn = re.sub(r"for t in \([0-9., ]+\): add\(pop\(\)", "for t in (" + ",".join(str(p) for p in sorted(pops)) + "): add(pop()", syn, count=1)
open(f"{out}/synth.py", "w").write(syn)
json.dump({"segments": segs, "segment_starts": starts, "scenes": st, "footage": FOOT, "outro": OUT, "duration": DUR},
          open(f"{out}/times.json", "w"), indent=1)
print(name, "footage", FOOT, "duration", DUR, "scenes", st)
