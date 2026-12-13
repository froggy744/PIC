import sys, os
sys.path.insert(0, '.')
from scenario import *
import batch1
from batch1 import transition, join, repeated_exports
from batch2 import restore, HOME
import signal, time

def reap():
    want = f"XDG_DATA_HOME={HOME / '.local/share'}".encode()
    for p in Path("/proc").iterdir():
        try:
            if p.name.isdigit() and want in (p / "environ").read_bytes().split(b"\0") and (p / "comm").read_text().strip() == "pic-rs":
                os.kill(int(p.name), signal.SIGKILL)
        except OSError:
            pass
    time.sleep(2)

batch1.BINS["84b"] = "bin/84b/pic-rs"
MM = {"MALLOC_MMAP_THRESHOLD_": "4194304"}
plan = []
for rep in range(3):
    for cfg, b, env in (("main", "main", None), ("pool", "84b", None), ("poolmm", "84b", MM)):
        plan += [(f"f-{cfg}-export-editor-{rep}", b, export_all, "editor", env),
                 (f"f-{cfg}-export-none-{rep}", b, export_all, None, env)]
plan += [("f-main-print-editor", "main", print_all, "editor", None),
         ("f-poolmm-print-editor", "84b", print_all, "editor", MM),
         ("f-poolmm-transition", "84b", export_all, transition, MM),
         ("f-poolmm-join-export", "84b", export_all, join, MM),
         ("f-main-repeat", "main", None, repeated_exports, None),
         ("f-poolmm-repeat", "84b", None, repeated_exports, MM),
         ("f-poolmm-gl-export-editor", "84b", export_all, "editor", dict(MM, GSK_RENDERER="gl"))]
for spec in plan:
    if (Path("runs") / spec[0] / "samples.json").exists():
        continue
    for attempt in range(2):
        reap(); restore(True)
        name, b, load, probe, env = spec
        os.environ["PIC_C84_BIN"] = batch1.BINS[b]
        for k, v in (env or {}).items():
            os.environ[k] = v
        ok = False
        try:
            run2(name, load, probe); ok = True
            print("done", name, flush=True)
        except Exception as error:
            print("FAILED", name, error, flush=True)
        finally:
            for k in (env or {}):
                os.environ.pop(k, None)
        reap()
        if ok:
            break
        import shutil; shutil.rmtree(Path("runs") / spec[0], ignore_errors=True)
restore(True)
