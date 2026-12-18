import numpy as np, wave, sys
SR=44100; DUR=34.9; N=int(SR*DUR); rng=np.random.default_rng(7)
BPM=124; B=60/BPM; BAR=4*B
L=np.zeros(N); R=np.zeros(N)
def at(t): return int(t*SR)
def add(sig, t, g=1.0, pan=0.0):
    i=at(t); 
    if i>=N: return
    s=sig[:N-i]*g; L[i:i+len(s)]+=s*(1-pan)**.5*1.0; R[i:i+len(s)]+=s*(1+pan)**.5*1.0
def env(n, dec): return np.exp(-np.arange(n)/SR/dec)
def lp(x, fc):   # FFT brick-ish lowpass with soft rolloff
    X=np.fft.rfft(x); f=np.fft.rfftfreq(len(x),1/SR); X*=1/(1+(f/fc)**4); return np.fft.irfft(X,len(x))
def hp(x, fc):
    X=np.fft.rfft(x); f=np.fft.rfftfreq(len(x),1/SR); X*=1/(1+(fc/np.maximum(f,1))**4); return np.fft.irfft(X,len(x))
def bp(x, lo, hi): return hp(lp(x,hi),lo)
def saw(freq, n, ph=0): t=np.arange(n)/SR; return 2*((t*freq+ph)%1)-1
note=lambda m: 440*2**((m-69)/12)
# progression Am F C G  (root midi, chord tones)
PROG=[(45,[57,60,64]),(41,[53,57,60]),(48,[55,60,64]),(43,[55,59,62])]
DROP=2.6; OUT=31.5
# ---- drums ----
n=at(.45); t=np.arange(n)/SR
kick=np.sin(2*np.pi*np.cumsum(45+110*np.exp(-t/.045))/SR)*env(n,.16); kick[:200]+=rng.normal(0,.5,200)*env(200,.002)
nh=at(.06); hat=hp(rng.normal(0,1,nh),7000)*env(nh,.018)
noh=at(.25); ohat=hp(rng.normal(0,1,noh),6000)*env(noh,.08)
ncl=at(.25); clap=bp(rng.normal(0,1,ncl),900,4000)*env(ncl,.07)
ncr=at(2.5); crash=hp(rng.normal(0,1,ncr),3000)*env(ncr,.7)
nim=at(1.5); ti=np.arange(nim)/SR; impact=np.sin(2*np.pi*np.cumsum(30+90*np.exp(-ti/.08))/SR)*env(nim,.45)+lp(rng.normal(0,1,nim),800)*env(nim,.25)*.6
# sidechain curve (ducks on every beat after drop)
sc=np.ones(N)
for k in range(int(DUR/B)+1):
    tb=k*B
    if DROP<=tb<OUT: i=at(tb); m=min(at(B),N-i); sc[i:i+m]=1-.65*np.exp(-np.arange(m)/SR/.11)
beat=0
for k in range(int(DUR/B)+1):
    tb=k*B
    if DROP-0.01<=tb<OUT:
        add(kick,tb,1.0)
        if k%2==1: add(clap,tb,.45,.1)
        add(ohat,tb+B/2,.18,.3)
        for s in (0,.25,.75): add(hat,tb+s*B,.13 if s else .08,-.35)
# ---- bass (8ths) ----
bass=np.zeros(N)
for k in range(int(DUR/(B/2))+1):
    tb=k*B/2
    if not (DROP<=tb<OUT): continue
    root=PROG[int(tb//BAR)%4][0]; n8=at(B/2*.9)
    s=saw(note(root),n8)+.5*np.sin(2*np.pi*note(root-12)*np.arange(n8)/SR)
    s*=np.minimum(1,np.arange(n8)/200)*env(n8,.18); i=at(tb); bass[i:i+n8]+=s[:N-i]
bass=lp(bass,420)*.55
# ---- pad (supersaw, whole film) ----
padL=np.zeros(N); padR=np.zeros(N)
for bar in range(int(DUR/BAR)+1):
    t0=bar*BAR; i=at(t0); n=min(at(BAR+.05),N-i)
    if n<=0: break
    _,ch=PROG[bar%4]
    for m in ch:
        for d,side in ((-.12,0),(.0,2),(.12,1),(-.05,1),(.07,0)):
            f=note(m)*2**(d/12); s=saw(f,n,ph=rng.random())*.12
            if side in (0,2): padL[i:i+n]+=s
            if side in (1,2): padR[i:i+n]+=s
ramp=np.clip(np.arange(N)/SR/DROP,0,1)   # intro swell
padL=lp(padL,1800)*(.35+.4*ramp); padR=lp(padR,1800)*(.35+.4*ramp)
# ---- arp (16ths) from My Goal onward ----
arp=np.zeros(N); GOAL=16.4
for k in range(int(DUR/(B/4))+1):
    tb=k*B/4
    if not (GOAL<=tb<OUT): continue
    _,ch=PROG[int(tb//BAR)%4]; m=ch[k%3]+12+(12 if k%8==7 else 0); n=at(.16)
    tt=np.arange(n)/SR; s=np.sign(np.sin(2*np.pi*note(m)*tt))*.5+np.sin(2*np.pi*note(m)*2*tt)*.3
    s*=env(n,.06); i=at(tb); arp[i:i+n]+=s[:N-i]
arp=lp(arp,3500)*.16
# ---- riser into drop ----
n=at(DROP); nz=rng.normal(0,1,n); riser=np.zeros(n); blk=2048
for j in range(0,n,blk):
    c=300+ (j/n)**2*9000; seg=nz[j:j+blk]; riser[j:j+len(seg)]=lp(seg,c)
riser*=np.linspace(0,1,n)**2*.35
add(riser,0)
add(crash,DROP,.35); add(impact,DROP,.9)
add(crash,OUT,.3); add(impact,OUT,1.0)
# ---- sfx: whooshes + pops ----
def whoosh(d=.55):
    n=at(d); nz=rng.normal(0,1,n); o=np.zeros(n); blk=1024
    for j in range(0,n,blk):
        p=j/n; c=600+5000*np.sin(np.pi*p); o[j:j+blk]=bp(nz[j:j+blk],c*.5,c)
    return o*np.sin(np.pi*np.linspace(0,1,n))**2
for t,p in ((2.3,0),(9.700000000000001,-.5),(16.299999999999997,.5),(22.299999999999997,-.3),(31.2,0)): add(whoosh(),t,.5,p)
def pop():
    n=at(.09); tt=np.arange(n)/SR; return np.sin(2*np.pi*np.cumsum(700+900*np.exp(-tt/.02))/SR)*env(n,.03)
for t in (0.25, 2.7, 9.8, 16.4, 31.85, 32.1): add(pop(),t,.28)
for t in (22.4, 22.75, 23.1, 23.45, 23.8, 24.15, 24.5, 24.85, 25.2, 25.55, 25.9, 26.25, 26.6, 26.95, 27.3, 27.65, 28.0, 28.35, 28.7, 29.05, 29.4, 29.75, 30.1, 30.45, 30.8, 31.15): add(pop(),t,.12)
# ---- mix ----
L+= (bass+arp*1.0)*sc + padL*sc*.9 ; R+= (bass+arp*.8)*sc + padR*sc*.9
fade=np.ones(N); fo=at(3.2); fade[-fo:]=np.linspace(1,0,fo)**1.5; L*=fade; R*=fade
fi=at(.05); L[:fi]*=np.linspace(0,1,fi); R[:fi]*=np.linspace(0,1,fi)
mx=max(abs(L).max(),abs(R).max()); L=np.tanh(1.4*L/mx)/np.tanh(1.4)*.89; R=np.tanh(1.4*R/mx)/np.tanh(1.4)*.89
out=(np.stack([L,R],1)*32767).astype('<i2')
with wave.open(sys.argv[1],'wb') as w: w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR); w.writeframes(out.tobytes())
print('ok', DUR)
