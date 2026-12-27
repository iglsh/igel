#!/usr/bin/env python3
"""Compares igel-fmt with rustfmt on many files.

    compare.py [options] corpus=directory ...

Formats every file on its own (no `mod` is followed) with both, in the edition of its package,
and reports the share of files both agree on and the most common kinds of difference. The output
of rustfmt is kept in the work directory, so that later runs only pay for igel-fmt.

    cargo build --release -p igel-fmt --example batch
    python3 -I crates/igel-fmt/tools/compare.py --sample 2000 registry=~/.cargo/registry/src
"""

import argparse
import collections
import concurrent.futures
import difflib
import hashlib
import os
import random
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
# Files handled at once, whose texts are in memory together.
CHUNK = 2000
EDITION_HEADER = re.compile(rb"^//@ *(?:\[\w+\])? *edition *: *(\d{4})", re.M)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("corpora", nargs="+", metavar="corpus=directory")
    parser.add_argument("--sample", type=int, help="files to take from each corpus")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--work", type=Path, default=Path("/tmp/igel-fmt-compare"))
    parser.add_argument("--batch", type=Path, default=ROOT / "target/release/examples/batch")
    parser.add_argument("--rustfmt", help="default: the one of the stable toolchain")
    parser.add_argument("--show", type=int, default=0, help="differences to print")
    parser.add_argument("--kind", help="print only differences of this kind")
    parser.add_argument("--list", type=Path, help="write the paths of differing files here")
    args = parser.parse_args()

    args.work.mkdir(parents=True, exist_ok=True)
    os.chdir(args.work)
    rustfmt = args.rustfmt or subprocess.check_output(
        ["rustup", "which", "--toolchain", "stable", "rustfmt"], text=True
    ).strip()
    listed = open(args.list, "w") if args.list else None
    failed = False
    for corpus in args.corpora:
        name, _, directory = corpus.partition("=")
        files = find_files(Path(directory).expanduser())
        if args.sample and args.sample < len(files):
            files = sorted(random.Random(args.seed).sample(files, args.sample))
        failed |= compare(name, files, rustfmt, args, listed)
    return failed


def find_files(directory):
    if directory.is_file():
        return [directory]
    found = []
    for base, dirs, names in os.walk(directory):
        dirs[:] = sorted(d for d in dirs if d not in (".git", "target"))
        found += [Path(base, n) for n in names if n.endswith(".rs")]
    return [f for f in sorted(found) if f.is_file()]


def edition_in(manifest, table):
    """The `edition` of a table of a manifest; an empty string if it has none."""
    try:
        text = manifest.read_text()
    except (OSError, ValueError):
        return None
    section = re.search(rf"^\[{re.escape(table)}\]\s*$(.*?)(?=^\[|\Z)", text, re.M | re.S)
    if not section:
        return None
    if re.search(r"^edition\s*(\.workspace\s*=|=\s*\{)", section[1], re.M):
        return "workspace"
    edition = re.search(r"^edition\s*=\s*[\"'](\d{4})", section[1], re.M)
    return edition[1] if edition else ""


def edition_of(directory, cache={}):
    """The edition a file in the directory has by its package."""
    if directory not in cache:
        edition = edition_in(directory / "Cargo.toml", "package")
        if edition is None and directory != directory.parent:
            edition = edition_of(directory.parent)
        elif edition == "workspace":
            roots = [directory, *directory.parents]
            found = (edition_in(d / "Cargo.toml", "workspace.package") for d in roots)
            edition = next(filter(None, found), None)
        cache[directory] = edition or "2015"
    return cache[directory]


def reference(source, edition, rustfmt, work):
    """What rustfmt makes of the source; None if it refuses it."""
    key = hashlib.sha1(source).hexdigest()
    path = work / "rustfmt" / edition / key[:2] / key
    refused = path.with_suffix(".err")
    if path.exists():
        return path.read_bytes()
    if refused.exists():
        return None
    path.parent.mkdir(parents=True, exist_ok=True)
    try:
        run = subprocess.run(
            [rustfmt, "--edition", edition], input=source, capture_output=True, timeout=60
        )
        out, err = run.stdout, run.stderr
    except subprocess.TimeoutExpired:
        out, err = b"", b"timeout"
    if not out and err:
        refused.write_bytes(err)
        return None
    path.write_bytes(out)
    return out


def compare(name, files, rustfmt, args, listed):
    """Reports on a corpus; true if there is a difference."""
    result = Result()
    for start in range(0, len(files), CHUNK):
        compare_chunk(files[start : start + CHUNK], rustfmt, args, listed, result)
    counts = result.counts
    total = counts.pop("files", 0)
    same = counts.pop("identical", 0)
    print(f"{name}: {same} of {total} files identical ({100 * same / max(total, 1):.2f} %)")
    for what, count in counts.most_common():
        print(f"    {what}: {count}")
    for kind, count in result.kinds.most_common(25):
        print(f"    {count:6} files  {kind}")
    rng = random.Random(args.seed)
    for texts in (result.refusals, result.shown):
        for text in rng.sample(texts, min(args.show, len(texts))):
            print(text)
    sys.stdout.flush()
    return same != total


class Result:
    def __init__(self):
        self.counts = collections.Counter()
        self.kinds = collections.Counter()
        self.shown = []
        self.refusals = []


def compare_chunk(files, rustfmt, args, listed, result):
    jobs = []
    out_dir = args.work / "igel-fmt"
    out_dir.mkdir(exist_ok=True)
    for i, file in enumerate(files):
        source = file.read_bytes()
        header = EDITION_HEADER.search(source)
        edition = header[1].decode() if header else edition_of(file.parent)
        jobs.append((file, edition, source, out_dir / str(i)))
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        expected = list(pool.map(lambda j: reference(j[2], j[1], rustfmt, args.work), jobs))
    for *_, out in jobs:
        out.unlink(missing_ok=True)
        out.with_suffix(".err").unlink(missing_ok=True)
    lines = "".join(f"{edition}\t{file}\t{out}\n" for file, edition, _, out in jobs)
    subprocess.run(
        ["nice", args.batch, str(args.jobs)], input=lines.encode(), check=True, timeout=600
    )

    counts = result.counts
    for (file, edition, source, out), want in zip(jobs, expected):
        got = out.read_bytes() if out.exists() else None
        error = out.with_suffix(".err")
        note = error.read_text(errors="replace").strip() if error.exists() else ""
        if want is None:
            counts["refused by rustfmt" + (", formatted here" if got is not None else "")] += 1
            if got is not None:
                result.refusals.append(f"{edition} {file}: formatted, rustfmt refuses")
            continue
        counts["files"] += 1
        if got == want:
            counts["identical"] += 1
            continue
        # rustfmt turns these into `\n` when it changes anything else.
        if got is not None and got.replace(b"\r\n", b"\n") == want:
            counts["identical but for keeping `\\r\\n`"] += 1
            continue
        if listed:
            listed.write(f"{edition}\t{file}\n")
            listed.flush()
        if got is None:
            counts["refused only here"] += 1
            result.refusals.append(f"{edition} {file}: {note}")
            continue
        hunks = differences(want.decode(errors="replace"), got.decode(errors="replace"))
        for kind in {k for k, _ in hunks}:
            result.kinds[kind] += 1
        for kind, hunk in hunks[:2]:
            if args.kind in (None, kind):
                result.shown.append(f"--- {kind}: {file}\n{hunk}")


def differences(want, got):
    """The kinds of difference with their text, `-` being rustfmt's lines."""
    a, b = want.split("\n"), got.split("\n")
    result = []
    for group in difflib.SequenceMatcher(None, a, b, autojunk=False).get_grouped_opcodes(2):
        lines = []
        first = None
        for tag, i1, i2, j1, j2 in group:
            if tag == "equal":
                lines += ["  " + line for line in a[i1:i2]]
                continue
            if first is None:
                first = (a[i1:i2] + b[j1:j2] or [""])[0], i1
            lines += ["- " + line for line in a[i1:i2]]
            lines += ["+ " + line for line in b[j1:j2]]
        result.append((kind_of(first[0], a, first[1]), "\n".join(lines[:40]) + "\n"))
        if len(result) > 20:
            break
    return result


def kind_of(line, lines, index):
    """Roughly what the line is a part of: the first word of what it is in."""
    text = line.strip()
    if text.startswith(("//", "/*", "*")):
        return "comment"
    if text.startswith("#"):
        return "attribute"
    indent = len(line) - len(line.lstrip())
    for above in reversed(lines[max(0, index - 200) : index + 1]):
        stripped = above.strip()
        if not stripped or len(above) - len(above.lstrip()) > indent:
            continue
        if macro := re.match(r"(?:[\w:]+::)?(\w+)!", stripped):
            return f"{macro[1]}!"
        word = re.match(r"(?:pub(?:\([^)]*\))? )?(?:unsafe |async |const )*([a-z]\w*)\b", stripped)
        if word and word[1] in KEYWORDS:
            return word[1]
        indent = min(indent, len(above) - len(above.lstrip()) - 1)
        if indent < 0:
            break
    return "other"


KEYWORDS = set(
    "use fn let impl trait struct enum union type const static mod extern match if while for loop "
    "return where macro macro_rules else".split()
)


if __name__ == "__main__":
    sys.exit(main())
