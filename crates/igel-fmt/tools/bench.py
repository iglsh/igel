#!/usr/bin/env python3
"""bench.py IGL PATH...

Times `IGL fmt` against rustfmt on every Rust file below each PATH that rustfmt accepts, on
copies: the best and the median of several alternating runs, and the CPU time they take.

The modules a file declares are empty in its copy, as rustfmt gives up on a file without them.
"""
import os
import re
import resource
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

RUNS = int(os.environ.get("RUNS", 5))
EDITION = "2024"
MODULE = re.compile(rb"^([ \t]*(?:pub(?:\([^)]*\))? +)?mod +\w+);", re.M)


def run(command):
    before, start = resource.getrusage(resource.RUSAGE_CHILDREN), time.perf_counter()
    subprocess.run(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wall = time.perf_counter() - start
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime
    return wall * 1000, cpu * 1000


def main():
    igl = [os.path.abspath(sys.argv[1]), "fmt", "--edition", EDITION]
    # Not the proxy of rustup, which takes time of its own.
    which = subprocess.run(["rustup", "which", "rustfmt"], capture_output=True, text=True)
    rustfmt = [which.stdout.strip(), "--edition", EDITION]
    for name in sys.argv[2:]:
        source = Path(name)
        found = [source] if source.is_file() else sorted(source.rglob("*.rs"))
        with tempfile.TemporaryDirectory() as work:
            # One directory each, so that no file finds its modules and is formatted twice.
            files = {}
            for i, file in enumerate(file for file in found if file.is_file()):
                target = Path(work, str(i), "f.rs")
                target.parent.mkdir()
                target.write_bytes(MODULE.sub(rb"\1 {}", file.read_bytes()))
                files[str(target)] = target.read_bytes()
            errors = subprocess.run(rustfmt + ["--check", *files], capture_output=True).stderr
            # They name the file, or one next to it that is missing.
            for i in set(re.findall(re.escape(work) + r"/(\d+)/", errors.decode())):
                files.pop(str(Path(work, i, "f.rs")), None)
            lines = sum(text.count(b"\n") for text in files.values())
            print(f"{name}: {len(files)} files, {lines:,} lines", flush=True)
            for mode in "check", "write":
                extra = ["--check"] if mode == "check" else []
                times = {"rustfmt": [], "igl": [], "igl, 1 thread": []}
                for _ in range(RUNS):
                    for tool, all_times in times.items():
                        if mode == "write":
                            for file, text in files.items():
                                Path(file).write_bytes(text)
                        if tool.endswith("thread"):
                            os.environ["RAYON_NUM_THREADS"] = "1"
                        command = rustfmt if tool == "rustfmt" else igl
                        all_times.append(run(command + extra + list(files)))
                        os.environ.pop("RAYON_NUM_THREADS", None)
                base = min(times["rustfmt"])[0]
                for tool, all_times in times.items():
                    walls = [wall for wall, _ in all_times]
                    cpu = min(cpu for _, cpu in all_times)
                    print(
                        f"  {mode} {tool:14} best {min(walls):7.1f} ms  median"
                        f" {statistics.median(walls):7.1f} ms  CPU {cpu:7.1f} ms"
                        f"  {base / min(walls):5.1f}x",
                        flush=True,
                    )


main()
