import sys, os
sys.path.insert(0, '.')
from scenario import *
from batch1 import one, repeated_exports

os.environ["C84_SYSCALL"] = "1"
plan = [("d-84-export-editor-sys", "84", export_all, "editor", None),
        ("d-84-repeat-mmap4m", "84", None, repeated_exports, {"MALLOC_MMAP_THRESHOLD_": "4194304"})]
from batch2 import restore
for spec in plan:
    restore(True)
    one(*spec)
restore(True)
