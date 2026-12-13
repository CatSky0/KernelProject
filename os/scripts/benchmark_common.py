"""Shared benchmark configuration and deterministic data helpers."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import sys

POLICIES = ("rr", "mlfq", "mlfq-runtime", "mlfq-aging")
SCENARIOS = ("mixed", "equal", "yield", "pressure", "churn", "overhead")
MODES = ("no-trace", "trace-off", "trace-on")
BENCH_VERSION = "0.8.0"
TARGET = "riscv64gc-unknown-none-elf"
MASK = (1 << 64) - 1


def load_neighbor(name):
    path = Path(__file__).with_name(f"{name}.py")
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def checksum(steps):
    state = 0x243F6A8885A308D3
    for _ in range(steps):
        rotated = ((state << 7) | (state >> 57)) & MASK
        state = (rotated * 0x9E3779B185EBCA87 + 0x632BE59BD9B4E019) & MASK
    return state & 0x7FFFFFFF


def workload(scene, override_steps=None):
    config = {
        "mixed": (0, 4, 131072, 4096),
        "equal": (1, 4, 524288, 4096),
        "yield": (2, 2, 524288, 4096),
        "churn": (3, 24, 32768, 4096),
        "overhead": (4, 3, 1048576, 4096),
    }
    if scene == "pressure":
        return {"front_tasks": 384, "front_steps": 32768, "bg_steps_per_batch": 8192,
                "initial_background_level": 2, "aging_ms": 200}
    number, count, steps, chunk = config[scene]
    steps = override_steps or steps
    return {"scene": number, "count": count, "steps": steps, "chunk": min(chunk, steps),
            "aging_ms": 200}


def expected_steps(config, ordinal):
    return config["steps"] * (4 if config["scene"] == 0 and ordinal % 2 == 0 else 1)


def read_json(path):
    return path.exists() and json.loads(path.read_text(encoding="utf-8")) or {}


def write_json(path, data):
    temp = path.with_suffix(path.suffix + ".tmp")
    temp.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    temp.replace(path)


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def source_hash(root):
    files = [root / "rust-toolchain.toml"]
    for directory in ("os", "user", "easy-fs", "easy-fs-fuse"):
        for path, folders, names in os.walk(root / directory):
            folders[:] = [name for name in folders if name not in {"target", "__pycache__", ".git"}]
            files.extend(Path(path) / name for name in names)
    digest = hashlib.sha256()
    for path in sorted(files):
        digest.update(path.relative_to(root).as_posix().encode() + b"\0")
        digest.update(bytes.fromhex(sha256(path)))
    return digest.hexdigest()
