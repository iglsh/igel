#!/usr/bin/env python3
"""Compare native urc builds, including startup, and verify linked programs.

python3 bench/hyprlift.py --compiler urc/target/debug/urc \
    --before /tmp/urc-before --repeat 5 --output /tmp/hyprlift.json
"""
import argparse
import json
import platform
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def positive(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be positive")
    return number


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, required=True)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--repeat", type=positive, default=5)
    parser.add_argument("--case", action="append", choices=["control", "drop_glue", "async_compact"])
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    compilers = {"after": args.compiler.resolve()}
    if args.before:
        compilers = {"before": args.before.resolve(), **compilers}
    report = {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "method": "one warmup; interleaved fresh compiler processes; no artifact cache; link outputs executed",
        "compilers": {name: {"path": str(path), "version": subprocess.check_output(
            [str(path), "--version"], text=True).strip()} for name, path in compilers.items()},
        "results": [],
    }
    with tempfile.TemporaryDirectory(prefix="hyprlift-bench-") as temporary:
        directory = Path(temporary)
        for case in args.case or ["control", "drop_glue", "async_compact"]:
            source = root / "urc/tests/run-pass" / f"{case}.rs"
            expected = source.with_suffix(".stdout").read_bytes()
            stderr_file = source.with_suffix(".stderr")
            expected_stderr = stderr_file.read_bytes() if stderr_file.exists() else b""
            for opt in ["0", "2"]:
                for emit in ["obj", "link"]:
                    samples = {name: [] for name in compilers}
                    for iteration in range(args.repeat + 1):
                        # Reverse alternate rounds to reduce order bias.
                        order = list(compilers.items())
                        if iteration % 2:
                            order.reverse()
                        for name, compiler in order:
                            artifact = directory / f"{name}-{case}-O{opt}-{emit}"
                            artifact.unlink(missing_ok=True)
                            command = [str(compiler), "--edition=2021", "-Coverflow-checks=off",
                                       f"-Copt-level={opt}", f"--emit={emit}", "--urc-time",
                                       "--out-dir", str(directory), str(source), "-o", str(artifact)]
                            started = time.perf_counter()
                            result = subprocess.run(command, capture_output=True, timeout=120)
                            elapsed = (time.perf_counter() - started) * 1000
                            if result.returncode:
                                raise RuntimeError(f"{command}:\n{result.stderr.decode(errors='replace')}")
                            if not artifact.is_file() or artifact.stat().st_size == 0:
                                raise RuntimeError(f"no native artifact: {command}")
                            if emit == "link":
                                run = subprocess.run([str(artifact)], capture_output=True, timeout=30)
                                if run.returncode or run.stdout != expected or run.stderr != expected_stderr:
                                    raise RuntimeError(f"incorrect execution: {command}\n{run}")
                            if iteration:
                                samples[name].append({"ms": elapsed, "bytes": artifact.stat().st_size,
                                                      "stages": result.stderr.decode(errors="replace").splitlines()})
                    row = {"case": case, "opt_level": opt, "emit": emit,
                           "samples": samples,
                           "median_ms": {name: statistics.median(s["ms"] for s in values)
                                         for name, values in samples.items()}}
                    report["results"].append(row)
                    print(f"{case:14} O{opt} {emit:4}: " + ", ".join(
                        f"{name} {value:.2f} ms" for name, value in row["median_ms"].items()), flush=True)
    if args.output:
        args.output.write_text(json.dumps(report, indent=2) + "\n")
        print(f"Raw results: {args.output}")


if __name__ == "__main__":
    main()
