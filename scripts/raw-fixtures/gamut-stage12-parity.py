#!/usr/bin/env python3
"""Compare stand-alone GLSL readbacks with CPU prototype float arrays."""
import argparse
import json
from pathlib import Path
import runpy

import numpy as np

model = runpy.run_path(str(Path(__file__).with_name("gamut-stage12.py")))


def load(path):
    return np.fromfile(path, dtype="<f4").reshape(-1, 4)[:, :3]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cpu", type=Path)
    parser.add_argument("gpu", type=Path)
    args = parser.parse_args()
    counts = json.loads((args.cpu/"gpu-fixture-counts.json").read_text())
    matrices = {}
    for name in model["NAMES"]:
        cpu, gpu = (load(args.cpu/f"{name}-cpu.rgba32f"),
                    load(args.gpu/f"{name}-gl.rgba32f"))
        if cpu.shape != gpu.shape or not np.isfinite(gpu).all():
            raise ValueError(f"invalid readback for {name}")
        batches = {"all": slice(None)}
        start = len(cpu) - sum(counts.values())
        batches["synthetic"] = slice(0, start)
        for fixture, count in counts.items():
            batches[fixture] = slice(start, start + count)
            start += count
        errors = {}
        for batch, mask in batches.items():
            a, b = cpu[mask], gpu[mask]
            float_error = np.max(np.abs(a-b), axis=-1)
            cie00 = model["de00"](model["d50_lab"](a), model["d50_lab"](b))
            errors[batch] = {"samples": len(a),
                             "linear_max_channel": model["summary"](float_error),
                             "de00": model["summary"](cie00)}
        matrices[name] = errors
    (args.gpu/"parity.json").write_text(json.dumps(matrices, indent=2, allow_nan=False))
    for name, v in matrices.items():
        row = v["all"]
        print(name, "max channel", round(row["linear_max_channel"]["max"], 7),
              "ΔE00 p95", round(row["de00"]["p95"], 6), "max", round(row["de00"]["max"], 6))


if __name__ == "__main__":
    main()
