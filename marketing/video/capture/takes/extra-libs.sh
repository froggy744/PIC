# add copies of two neutral libraries to the capture registry (PIC must be stopped)
H=$CAP/home/.local/share/pic-rs; L=/home/peet/.local/share/pic-rs/libraries
for n in RAW Demo-2; do rm -f $H/libraries/$n.db*; sqlite3 -readonly "file:$L/$n.db?mode=ro" ".backup '$H/libraries/$n.db'"; done
python3 - "$H" <<'PY'
import json,sys,os
H=sys.argv[1]; real=json.load(open('/home/peet/.local/share/pic-rs/libraries.json'))
d=json.load(open(H+'/libraries.json'))
for l in real['libraries']:
    b=os.path.basename(l['path'])
    if b in ('RAW.db','Demo-2.db'):
        l=dict(l); l['path']=H+'/libraries/'+b
        if b=='Demo-2.db': l['name']='Demo V1.01'
        d['libraries'].append(l)
json.dump(d,open(H+'/libraries.json','w'),indent=1)
PY
