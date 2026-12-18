import json, os, random
HERE = os.path.dirname(os.path.abspath(__file__))
names = {'apperture':'Aperture','aqua':'Aqua','archive ledger':'Archive Ledger','aurora':'Aurora','christmas-cranberry':'Christmas Cranberry','christmas-evergreen':'Christmas Evergreen','christmas-frost':'Christmas Frost','darkroom':'Darkroom','frappe':'Catppuccin Frappe','gallery-white':'Gallery White','GbandV2':'GBand v2','glass':'Apple Liquid Glass','grey':'Neutral Grey','iDark':'iDark','lars':'LCARS','latte':'Latte Lavender','Monochrome-Studio':'Monochrome Studio','neomorphism':'Neumorphism — Soft UI','nord':'Nord','Picasa-3':'Picasa 3','PIC-Dark':'PIC Pro Dark','PIC-Default':'PIC Default','purple':'Purple/Pink','retro':'Retro','scrapbook':'PIC Scrapbook','snowleopard':'Snow Leopard','standard':'Standard GTK4','teal':'Teal','Terminal':'Terminal','tron':'TRON Cinematic','velvet-dusk':'Velvet Dusk','whitesur-duo':'WhiteSur Duo','windows old':'Windows Old Screen'}
f = lambda t: t.replace(' ','_')
slides = []  # (start, dur, kind, src, label)
t = 2.6
for th in ['christmas-evergreen','christmas-cranberry','christmas-frost']:
    slides.append((t,1.2,'img',f'assets/shots/{f(th)}_home.jpg',names[th])); slides.append((t+1.2,1.2,'img',f'assets/shots/{f(th)}_all.jpg',names[th])); t+=2.4
XS=t  # 9.8
for th in ['darkroom','gallery-white','whitesur-duo']:
    slides.append((t,1.1,'img',f'assets/shots/{f(th)}_home.jpg',names[th])); slides.append((t+1.1,1.1,'img',f'assets/shots/{f(th)}_all.jpg',names[th])); t+=2.2
MX=t  # 16.4
slides.append((t,1.6,'img','assets/shots/Terminal_home.jpg','Terminal')); t+=1.6
slides.append((t,2.2,'vid','assets/rain.mp4','Screensaver · Matrix Rain')); t+=2.2
slides.append((t,2.2,'vid','assets/matrix.mp4','Screensaver · Matrix Ken Burns')); t+=2.2
MO=t  # 22.4
featured={'christmas-evergreen','christmas-cranberry','christmas-frost','darkroom','gallery-white','whitesur-duo','Terminal'}
rest=[k for k in ['PIC-Default','PIC-Dark','scrapbook','glass','aqua','archive ledger','latte','Monochrome-Studio','neomorphism','Picasa-3','purple','retro','snowleopard','teal','windows old','apperture','aurora','frappe','GbandV2','iDark','lars','grey','nord','tron','velvet-dusk','standard']]
assert set(rest)|featured==set(names) and len(rest)==26, len(rest)
d=0.35
for th in rest:
    slides.append((round(t,3),d,'img',f'assets/shots/{f(th)}_home.jpg',names[th])); t+=d
OUT=round(t,2); END=round(OUT+3.4,2)
print(XS,MX,MO,OUT,END)
json.dump(dict(XS=XS,MX=MX,MO=MO,OUT=OUT,END=END,cuts=[s[0] for s in slides]),open(os.path.join(HERE,'times.json'),'w'))

sl=[]
for i,(s,du,k,src,lab) in enumerate(slides):
    if k=='img':
        sl.append(f'<div class="slide" id="s{i}"><img src="{src}" alt="" /><div class="name">{lab}</div></div>')
    else:
        sl.append(f'<div class="slide" id="s{i}"><video id="v{i}" class="clip" data-start="{s}" data-duration="{du}" data-track-index="0" src="{src}" muted playsinline></video><div class="name">{lab}</div></div>')
random.seed(4)
snow=''.join(f'<i class="flake" style="left:{random.randint(0,1900)}px;top:{random.randint(-200,1000)}px;width:{(w:=random.choice([4,6,8,10]))}px;height:{w}px;opacity:{random.uniform(.35,.9):.2f}"></i>' for _ in range(70))
wall=''.join(f'<img src="assets/shots/{f(k)}_home.jpg" alt="" />' for k in list(names)[:33]+list(names)[:3])
timeline=json.dumps([[s,du] for (s,du,_,_,_) in slides])

html=f'''<!doctype html>
<html lang="en" data-resolution="landscape">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=1920, height=1080" />
    <script src="https://cdn.jsdelivr.net/npm/gsap@3.15.0/dist/gsap.min.js"></script>
    <style>
      @font-face {{ font-family: 'PIC Display'; src: url('assets/InterDisplay-BlackItalic.ttf'); font-weight: 900; font-style: italic; }}
      @font-face {{ font-family: 'PIC Text'; src: url('assets/Inter-ExtraBold.ttf'); font-weight: 800; }}
      :root {{ --bg: #0b0d12; --bg2: #151a24; --blue: #2f6bff; --sky: #7fb2ff; --red: #e04a4a; --green: #39d26b; --ink: #fff; --acc: #7fb2ff; }}
      * {{ margin: 0; padding: 0; box-sizing: border-box; }}
      html, body {{ width: 1920px; height: 1080px; overflow: hidden; background: var(--bg); }}
      #root {{ position: relative; width: 1920px; height: 1080px; overflow: hidden; font-family: 'PIC Text', sans-serif; color: var(--ink);
        background: radial-gradient(90% 80% at 50% 70%, #18223a 0%, var(--bg2) 45%, var(--bg) 100%); }}
      #tint {{ position: absolute; inset: 0; opacity: 0; }}
      #tint.xmas {{ background: radial-gradient(90% 80% at 50% 70%, #1f4a33 0%, #12261c 50%, #0a120d 100%); }}
      #tint2 {{ position: absolute; inset: 0; opacity: 0; background: radial-gradient(90% 80% at 50% 70%, #0d3b1a 0%, #06140a 55%, #000 100%); }}
      #glow {{ position: absolute; left: 360px; top: 260px; width: 1200px; height: 800px; border-radius: 50%;
        background: radial-gradient(circle, rgba(47,107,255,.32), rgba(127,178,255,.08) 45%, transparent 70%); filter: blur(40px); }}
      .flake {{ position: absolute; border-radius: 50%; background: #fff; }}
      #snow {{ position: absolute; inset: 0; opacity: 0; }}

      #wall {{ position: absolute; left: -120px; top: -80px; width: 2400px; display: grid; grid-template-columns: repeat(6, 384px); gap: 16px; transform: rotate(-8deg); }}
      #wall img {{ width: 384px; height: 216px; border-radius: 10px; object-fit: cover; }}
      #wallshade {{ position: absolute; inset: 0; background: radial-gradient(60% 60% at 50% 50%, rgba(8,10,14,.72), rgba(8,10,14,.35)); }}
      #intro {{ position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; }}
      #intro .big {{ font: 900 italic 190px/1 'PIC Display'; letter-spacing: -.04em; }}
      #intro .big .hl {{ color: var(--sky); }}
      #i-logo {{ height: 60px; margin-bottom: 34px; }}

      #logo {{ position: absolute; top: 70px; right: 216px; height: 36px; }}
      .cap {{ position: absolute; left: 216px; top: 44px; width: 1300px; height: 150px; }}
      .kick {{ display: inline-flex; align-items: center; gap: 14px; font: 800 28px/1 'PIC Text'; letter-spacing: .18em; color: var(--acc); text-transform: uppercase; }}
      .kick::before {{ content: ''; width: 46px; height: 5px; background: var(--acc); border-radius: 3px; }}
      .new {{ background: var(--blue); color: #fff; padding: 7px 12px; border-radius: 8px; letter-spacing: .12em; margin-right: -2px; }}
      .ttl {{ margin-top: 16px; font: 900 italic 76px/1.0 'PIC Display'; letter-spacing: -.03em; white-space: nowrap; }}
      .line {{ display: inline-block; overflow: hidden; padding: 4px 6px 12px 0; }}
      .w {{ display: inline-block; margin-right: .22em; }}
      .hl {{ color: var(--acc); }}
      #c1 {{ --acc: #f2c14e; }} #c3 {{ --acc: var(--green); }}

      #stage {{ position: absolute; inset: 0; perspective: 2400px; }}
      #win {{ position: absolute; left: 216px; top: 216px; width: 1488px; height: 837px; border-radius: 22px; overflow: hidden; opacity: 0;
        background: #000; box-shadow: 0 50px 120px rgba(0,0,0,.6), 0 0 0 2px rgba(255,255,255,.10); }}
      .slide {{ position: absolute; inset: 0; opacity: 0; }}
      .slide img, .slide video {{ position: absolute; inset: 0; width: 1488px; height: 837px; object-fit: cover; }}
      .name {{ position: absolute; left: 28px; bottom: 28px; padding: 14px 26px; border-radius: 999px; background: rgba(10,12,16,.78);
        border: 2px solid rgba(255,255,255,.18); font: 800 34px/1 'PIC Text'; color: #fff; }}
      #count {{ position: absolute; right: 244px; top: 120px; font: 900 italic 76px/1 'PIC Display'; color: var(--sky); opacity: 0; }}

      #wipe {{ position: absolute; top: -400px; left: 0; width: 420px; height: 1900px; background: var(--blue); z-index: 20; }}
      #outro {{ position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; z-index: 10; }}
      #o-logo {{ height: 110px; }}
      #outro .ttl {{ font-size: 96px; margin-top: 34px; }}
      #outro .hl {{ color: var(--sky); }}
      #outro .tag {{ margin-top: 26px; font: 800 28px/1 'PIC Text'; letter-spacing: .32em; color: var(--sky); }}
      .chip {{ display: inline-flex; align-items: center; gap: 12px; padding: 14px 26px; border-radius: 999px; margin-top: 54px;
        background: rgba(255,255,255,.08); border: 2px solid rgba(127,178,255,.55); font: 800 30px/1 'PIC Text'; color: #fff; }}
      .chip b {{ color: var(--sky); }}
    </style>
  </head>
  <body>
    <div id="root" data-composition-id="main" data-start="0" data-duration="{END}" data-width="1920" data-height="1080">
      <div id="tint" class="xmas"></div><div id="tint2"></div>
      <div id="glow"></div>
      <div id="snow" data-layout-ignore>{snow}</div>

      <div id="introwrap" class="clip" data-start="0" data-duration="2.7" data-track-index="2">
        <div id="wall" data-layout-ignore>{wall}</div>
        <div id="wallshade"></div>
        <div id="intro">
          <img id="i-logo" src="assets/logo.png" alt="" />
          <div class="big"><span class="line"><span class="w">33</span><span class="w hl">themes.</span></span></div>
        </div>
      </div>

      <img id="logo" src="assets/logo.png" alt="" />
      <div class="cap clip" id="c1" data-start="2.6" data-duration="{XS-2.6:.2f}" data-track-index="1">
        <div class="kick">Christmas collection</div>
        <h2 class="ttl"><span class="line"><span class="w">Deck</span><span class="w">the</span><span class="w hl">library.</span></span></h2>
      </div>
      <div class="cap clip" id="c2" data-start="{XS}" data-duration="{MX-XS:.2f}" data-track-index="1">
        <div class="kick"><span class="new">New</span>Just added</div>
        <h2 class="ttl"><span class="line"><span class="w">Darkroom.</span><span class="w">Gallery.</span><span class="w hl">WhiteSur.</span></span></h2>
      </div>
      <div class="cap clip" id="c3" data-start="{MX}" data-duration="{MO-MX:.2f}" data-track-index="1">
        <div class="kick">Terminal theme</div>
        <h2 class="ttl"><span class="line"><span class="w">Plus</span><span class="w">a</span><span class="w hl">code-rain</span><span class="w hl">screensaver.</span></span></h2>
      </div>
      <div class="cap clip" id="c4" data-start="{MO}" data-duration="{OUT-MO:.2f}" data-track-index="1">
        <div class="kick">And many more</div>
        <h2 class="ttl"><span class="line"><span class="w">Light,</span><span class="w">dark,</span><span class="w hl">retro.</span></span></h2>
      </div>

      <div id="stage"><div id="win">
        {''.join(sl)}
      </div></div>

      <div id="outro" class="clip" data-start="{OUT}" data-duration="{END-OUT:.2f}" data-track-index="2">
        <img src="assets/logo.png" alt="" id="o-logo" />
        <h2 class="ttl"><span class="line"><span class="w">Pick</span><span class="w">your</span><span class="w hl">look.</span></span></h2>
        <div class="tag" id="o-tag">33 THEMES · SWITCH LIVE · FREE FOR LINUX</div>
        <div class="chip" id="o-chip">⬇️ github.com/<b>froggy744/PIC</b></div>
      </div>

      <div id="wipe"></div>
      <audio id="music" data-start="0" data-duration="{END}" data-track-index="3" data-volume="1" src="assets/soundtrack.mp3"></audio>
    </div>

    <script>
      const tl = gsap.timeline({{ paused: true }});
      const E = 'power3.out';
      const END = {END}, XS = {XS}, MX = {MX}, MO = {MO}, OUT = {OUT};
      const SL = {timeline};

      // intro wall
      tl.fromTo('#wall', {{ x: 0, y: 0 }}, {{ x: -260, y: -60, duration: 2.7, ease: 'none' }}, 0);
      tl.fromTo('#i-logo', {{ y: -10 }}, {{ y: 0, duration: .8, ease: E }}, 0);
      tl.fromTo('#intro .big', {{ scale: 1.12 }}, {{ scale: 1, duration: 1.2, ease: 'expo.out' }}, 0);
      tl.to('#introwrap', {{ opacity: 0, duration: .3 }}, 2.35);

      tl.set('#glow', {{ opacity: .8 }}, 0);
      tl.from('#logo', {{ opacity: 0, duration: .4 }}, 2.6);

      // backgrounds per section
      tl.to('#tint', {{ opacity: 1, duration: .5 }}, 2.5); tl.to('#tint', {{ opacity: 0, duration: .5 }}, XS - .2);
      tl.to('#snow', {{ opacity: 1, duration: .5 }}, 2.5); tl.to('#snow', {{ opacity: 0, duration: .5 }}, XS - .2);
      tl.fromTo('.flake', {{ y: -120 }}, {{ y: 380, x: '+=40', duration: XS - 2.4, ease: 'none' }}, 2.4);
      tl.to('#tint2', {{ opacity: 1, duration: .4 }}, MX); tl.to('#tint2', {{ opacity: 0, duration: .4 }}, MO - .1);

      // window + slides
      tl.set('#win', {{ transformPerspective: 2400 }}, 0);
      tl.fromTo('#win', {{ opacity: 0, y: 120, rotateX: 14, scale: .92 }}, {{ opacity: 1, y: 0, rotateX: 0, scale: 1, duration: .8, ease: 'expo.out' }}, 2.45);
      SL.forEach(([s, d], i) => {{
        const fast = d < .5;
        tl.set('#s' + i, {{ opacity: 1, zIndex: i + 1 }}, s);
        if (!fast) tl.fromTo('#s' + i + ' > img, #s' + i + ' > video', {{ scale: 1.0 }}, {{ scale: 1.04, duration: d, ease: 'none' }}, s);
        if (!fast) tl.from('#s' + i + ' .name', {{ x: -40, opacity: 0, duration: .3, ease: E }}, s + .05);
        tl.set('#s' + i, {{ opacity: 0 }}, s + d + (i === SL.length - 1 ? 0 : .05));
      }});
      tl.to('#win', {{ rotateY: -3, duration: XS - 3.2, ease: 'sine.inOut' }}, 3.2);
      tl.to('#win', {{ rotateY: 3, duration: MX - XS, ease: 'sine.inOut' }}, XS);
      tl.to('#win', {{ rotateY: 0, scale: 1.03, duration: MO - MX, ease: 'sine.inOut' }}, MX);
      tl.to('#win', {{ scale: 1.0, duration: .5, ease: E }}, MO);
      tl.to('#win', {{ y: 900, rotateX: -18, scale: .85, opacity: 0, duration: .6, ease: 'expo.in' }}, OUT - .55);

      function caption(id, start, end) {{
        const s = '#' + id;
        tl.from(s + ' .kick', {{ clipPath: 'inset(0 100% 0 0)', duration: .35, ease: E }}, start);
        tl.from(s + ' .w', {{ yPercent: 115, rotate: 6, opacity: 0, duration: .5, stagger: .07, ease: 'back.out(1.8)' }}, start + .08);
        tl.to(s + ' .w', {{ yPercent: -115, opacity: 0, duration: .25, stagger: .02, ease: 'power2.in' }}, end - .32);
        tl.to(s + ' .kick', {{ opacity: 0, x: -30, duration: .25, ease: 'power2.in' }}, end - .3);
      }}
      caption('c1', 2.65, XS); caption('c2', XS + .05, MX); caption('c3', MX + .05, MO); caption('c4', MO + .05, OUT);

      tl.set('#wipe', {{ x: -900, rotation: 16 }}, 0);
      tl.fromTo('#wipe', {{ x: -900 }}, {{ x: 2400, duration: .6, ease: 'power3.inOut', immediateRender: false }}, OUT - .3);
      tl.to('#logo', {{ opacity: 0, duration: .3 }}, OUT - .3);
      tl.from('#o-logo', {{ scale: .4, opacity: 0, duration: .7, ease: 'back.out(1.8)' }}, OUT + .05);
      tl.from('#outro .w', {{ yPercent: 115, opacity: 0, duration: .55, stagger: .1, ease: 'back.out(1.8)' }}, OUT + .3);
      tl.from('#o-tag', {{ y: 30, scale: 1.2, opacity: 0, duration: .6, ease: E }}, OUT + .4);
      tl.from('#o-chip', {{ y: 40, opacity: 0, scale: .7, duration: .5, ease: 'back.out(2.2)' }}, OUT + .55);

      window.__timelines = window.__timelines || {{}};
      window.__timelines['main'] = tl;
      tl.seek(0);
    </script>
  </body>
</html>
'''
open(os.path.join(HERE,'index.html'),'w').write(html)
