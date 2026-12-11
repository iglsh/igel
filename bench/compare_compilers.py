#!/usr/bin/env python3
"""Sequential workspace check/build comparison; never count failures as wins.

Run from any directory: python3 bench/compare_compilers.py --mode check
Dependencies must already be available offline. Each invocation creates fresh
output directories and a private writable Igel CAS; its cold run explicitly
disables artifact restoration. Both tools keep source/SDK caches.
URC checking currently provides fewer guarantees than rustc checking.
"""
import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("check", "build"), default="check")
    parser.add_argument("--release", action="store_true")
    parser.add_argument("--warm-runs", type=int, default=3)
    parser.add_argument("--cold-runs", type=int, default=1, help="Fresh targets per run, alternating tool order")
    parser.add_argument("--jobs", type=int, help="Use the same job limit for both tools")
    parser.add_argument("--frontend-threads", help="Igel frontend thread setting: off, auto, or a positive count")
    parser.add_argument("--urc-batch", choices=("on", "off"), help="Select shared workspace compilation")
    parser.add_argument("--igl", type=Path)
    parser.add_argument("--project", type=Path)
    parser.add_argument("--igel-home", type=Path, help="Writable isolated Igel cache (defaults inside this experiment)")
    parser.add_argument("--verify-bin", action="append", default=[], help="Execute this built binary after each successful build")
    args = parser.parse_args()
    if args.cold_runs < 1 or args.warm_runs < 0:
        parser.error("--cold-runs must be positive and --warm-runs nonnegative")
    if args.jobs is not None and args.jobs < 1:
        parser.error("--jobs must be positive")
    if args.frontend_threads is not None and args.frontend_threads not in ("off", "auto"):
        if not args.frontend_threads.isdigit() or int(args.frontend_threads) < 1:
            parser.error("--frontend-threads must be off, auto, or a positive count")
    repo = Path(__file__).resolve().parents[1]
    project = (args.project or repo).resolve()
    igl = (args.igl or repo / "target/debug/igl").resolve()
    out = project / ".igel/compiler-bench" / time.strftime("%Y%m%d-%H%M%S")
    out.mkdir(parents=True, exist_ok=False)
    env = dict(os.environ)
    for name in list(env):
        if name.startswith("IGEL_") or name in (
            "URC", "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
            "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR", "CARGO_INCREMENTAL",
        ):
            del env[name]
    env.update(NO_COLOR="1", CARGO_TERM_COLOR="never")
    env["IGEL_HOME"] = str((args.igel_home or out / "igel-home").resolve())
    result = {"mode": args.mode, "release":args.release, "project": str(project), "jobs": args.jobs,
              "cold_runs": args.cold_runs,
              "frontend_threads": args.frontend_threads, "urc_batch": args.urc_batch,
              "machine": platform.platform(), "igel_home":env["IGEL_HOME"],
              "runs": [], "versions": {}}
    for name, cmd in (("cargo", [shutil.which("cargo"), "--version"]),
                      ("rustc", [shutil.which("rustc"), "-vV"]),
                      ("igl", [str(igl), "--version"])):
        result["versions"][name] = subprocess.check_output(cmd, env=env, text=True).strip()
    path = out / "results.json"

    targets = {}

    def run(tool, cold, trial=0):
        if cold:
            suffix = f"-{trial}" if args.cold_runs > 1 else ""
            targets[tool] = out / f"{tool}-target{suffix}"
        number = sum(r["tool"] == tool for r in result["runs"])
        command = [str(igl) if tool == "igl-urc" else shutil.which("cargo"),
                   args.mode, "--workspace", "--offline", "--locked",
                   "--target-dir", str(targets[tool])]
        if args.release:
            command.append("--release")
        if tool == "igl-urc":
            command += ["--compiler", "urc"]
            if cold:
                command += ["--rebuild-all"]
        if args.jobs is not None:
            command += ["-j", str(args.jobs)]
        logfile = out / f"{tool}-{number}.log"
        start = time.perf_counter()
        with logfile.open("wb") as log:
            run_env = dict(env)
            if tool == "igl-urc" and args.frontend_threads is not None:
                run_env["IGEL_BUILD_FRONTEND_THREADS"] = args.frontend_threads
            if tool == "igl-urc" and args.urc_batch is not None:
                run_env["IGEL_URC_BATCH"] = "1" if args.urc_batch == "on" else "0"
            code = subprocess.run(command, cwd=project, env=run_env, stdout=log, stderr=log).returncode
        record = dict(tool=tool, cold=cold, seconds=time.perf_counter() - start,
                      returncode=code, command=command, log=str(logfile))
        if code == 0 and args.mode == "build" and args.verify_bin:
            record["verification"] = []
            for name in args.verify_bin:
                executable = targets[tool] / ("release" if args.release else "debug") / name
                checked = subprocess.run([str(executable)], capture_output=True, text=True, timeout=30)
                record["verification"].append(dict(binary=name, returncode=checked.returncode,
                    stdout=checked.stdout, stderr=checked.stderr))
                if checked.returncode:
                    code = checked.returncode
                    record["returncode"] = code
        result["runs"].append(record)
        path.write_text(json.dumps(result, indent=2) + "\n")
        print(f"{tool} {'cold' if cold else 'warm'}: {record['seconds']:.3f}s (exit {code})", flush=True)
        return code == 0

    order = ("cargo-rustc", "igl-urc")
    passed = dict.fromkeys(order, True)
    for trial in range(args.cold_runs):
        for tool in order if trial % 2 == 0 else reversed(order):
            passed[tool] = run(tool, True, trial) and passed[tool]
    for repeat in range(args.warm_runs):
        for tool in order if repeat % 2 == 0 else reversed(order):
            if passed[tool]:
                passed[tool] = run(tool, False)
    if args.cold_runs > 1:
        for tool in passed:
            cold = [r["seconds"] for r in result["runs"]
                    if r["tool"] == tool and r["cold"] and r["returncode"] == 0]
            if len(cold) == args.cold_runs:
                print(f"{tool} cold median: {statistics.median(cold):.3f}s")
    for tool in passed:
        warm = [r["seconds"] for r in result["runs"]
                if r["tool"] == tool and not r["cold"] and r["returncode"] == 0]
        if warm:
            print(f"{tool} warm median: {statistics.median(warm):.3f}s")
    print(path)
    return 0 if all(passed.values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
