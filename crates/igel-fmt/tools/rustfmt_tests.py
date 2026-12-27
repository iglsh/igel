#!/usr/bin/env python3
"""Runs rustfmt's own tests, whose directory is the argument, on igel-fmt.

    cargo build --release -p igel-fmt --example batch
    python3 rustfmt_tests.py path/to/rustfmt/tests --show 10

A test is a file in `source`, with its options in comments, and the file of the same name in
`target`; what is in `target` also has to stay as it is. The tests can be newer than the
installed rustfmt, so where all options are stable, differences are told apart by whether that
rustfmt passes the test.
"""

import argparse
import difflib
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
# Unstable options and a style that igel-fmt does not have.
UNSUPPORTED = re.compile(
    r"rustfmt-(file_lines|skip_macro_invocations|style_edition: 2027|config: issue-3779)"
    r"|^\s*(std::|core::)?cfg_select! *[{(\[]", re.M
)
OPTION = re.compile(r"^\s*//@?\s*rustfmt-([^:]+):\s*(\S+)", re.M)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("tests", type=Path)
    parser.add_argument("--work", type=Path, default=Path("/tmp/igel-fmt-tests"))
    parser.add_argument("--batch", type=Path, default=ROOT / "target/release/examples/batch")
    parser.add_argument("--rustfmt", help="default: the one of the stable toolchain")
    parser.add_argument("--show", type=int, default=0, help="differences to print")
    parser.add_argument("--filter", default="", help="only tests with this in their path")
    parser.add_argument("--all", action="store_true", help="show also what rustfmt fails")
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    which = ["rustup", "which", "--toolchain", "stable", "rustfmt"]
    rustfmt = args.rustfmt or subprocess.check_output(which, text=True, cwd=args.work).strip()

    jobs = []
    unsupported = 0
    for kind in "source", "target":
        for file in sorted((args.tests / kind).rglob("*.rs")):
            target = args.tests / "target" / file.relative_to(args.tests / kind)
            if args.filter not in str(file) or not target.exists():
                continue
            if UNSUPPORTED.search(target.read_text()):
                unsupported += 1
            else:
                jobs.append((kind, file, target))
    lines = []
    for i, (_, file, _) in enumerate(jobs):
        config = args.work / f"{i}.toml"
        config.write_text(config_of(file, args.tests))
        out = args.work / str(i)
        out.unlink(missing_ok=True)
        out.with_suffix(".err").unlink(missing_ok=True)
        lines.append(f"{config}\t{file}\t{out}\n")
    subprocess.run([args.batch, "2"], input="".join(lines).encode(), check=True)

    passed = {"source": 0, "target": 0}
    total = {"source": 0, "target": 0}
    like_rustfmt = 0
    shown = 0
    for i, (kind, file, target) in enumerate(jobs):
        out = args.work / str(i)
        total[kind] += 1
        want = target.read_text().replace("\r\n", "\n")
        if out.exists():
            got = out.read_bytes().decode(errors="replace").replace("\r\n", "\n")
            note = ""
        else:
            got, note = "", out.with_suffix(".err").read_text()
        if got == want:
            passed[kind] += 1
            continue
        reference = reference_output(rustfmt, file, args.work / f"{i}.toml")
        is_like = got == reference if reference is not None else False
        like_rustfmt += is_like
        if shown < args.show and (args.all or not is_like):
            shown += 1
            also = "" if reference in (None, want) else ", also by rustfmt in another way"
            print(f"--- {file.relative_to(args.tests)} fails{also}: {note}")
            if not note:
                diff = difflib.unified_diff(want.split("\n"), got.split("\n"), n=1, lineterm="")
                print("\n".join(list(diff)[2:42]))
    for kind in passed:
        print(f"{kind}: {passed[kind]} of {total[kind]} pass")
    print(f"{unsupported} left out for options or styles that igel-fmt does not have")
    print(f"{like_rustfmt} of the others are formatted as by the installed rustfmt")


def options_of(file):
    return dict(OPTION.findall(file.read_text(errors="replace")))


def config_of(file, tests):
    options = options_of(file)
    text = ""
    if name := options.pop("config", None):
        text = (tests / "config" / name).read_text()
    for key, value in options.items():
        if not re.fullmatch(r"\d+|true|false", value) or key.endswith("edition"):
            value = '"' + value.strip('"') + '"'
        text = re.sub(rf"^{key}\s*=.*\n?", "", text, flags=re.M)
        text += f"{key} = {value}\n"
    return text


def reference_output(rustfmt, file, config):
    """None if an option needs a nightly rustfmt."""
    options = ",".join(re.sub(r'\s*=\s*"?([^"]*)"?', r"=\1", l) for l in config.read_text().split("\n") if l)
    arguments = ["--config", options] if options else []
    try:
        run = subprocess.run(
            [rustfmt, *arguments], input=file.read_bytes(), capture_output=True, timeout=60, cwd="/"
        )
    except subprocess.TimeoutExpired:
        return None
    if b"unstable" in run.stderr or b"nightly" in run.stderr or not run.stdout:
        return None
    return run.stdout.decode().replace("\r\n", "\n")


if __name__ == "__main__":
    main()
