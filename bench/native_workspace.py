#!/usr/bin/env python3
"""Generate a native build workload with four dependency chains and two binaries.

python3 bench/native_workspace.py /tmp/native-workspace --crates 40
python3 bench/compare_compilers.py --project /tmp/native-workspace --mode build \
    --cold-runs 3 --warm-runs 5 --verify-bin first --verify-bin second
"""
import argparse
import json
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--crates", type=int, default=40)
    args = parser.parse_args()
    if args.crates < 4 or args.crates % 4:
        parser.error("--crates must be a positive multiple of four")
    root = args.directory.resolve()
    if root.exists() and any(root.iterdir()):
        parser.error("choose an empty directory")
    root.mkdir(parents=True, exist_ok=True)
    members = []
    for index in range(args.crates):
        name = f"component_{index:02}"
        members.append(name)
        package = root / name
        (package / "src").mkdir(parents=True)
        dependency = "" if index < 4 else f'\n[dependencies]\ncomponent_{index-4:02}={{path="../component_{index-4:02}"}}\n'
        (package / "Cargo.toml").write_text(f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2021"\n' + dependency)
        value = "x+1" if index < 4 else f"component_{index-4:02}::value(x)+1"
        (package / "src/lib.rs").write_text(f"pub fn value(x:u64)->u64 {{{value}}}\n")
    leaves = range(args.crates - 4, args.crates)
    for name in ["first", "second"]:
        members.append(name)
        package = root / name
        (package / "src").mkdir(parents=True)
        (package / "Cargo.toml").write_text(f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2021"\n[dependencies]\n' +
            "".join(f'component_{index:02}={{path="../component_{index:02}"}}\n' for index in leaves))
        value = "+".join(f"component_{index:02}::value(0)" for index in leaves)
        (package / "src/main.rs").write_text(f'fn main(){{let total={value};assert_eq!(total,{args.crates});println!("native workspace {{}}",total);}}\n')
    (root / "Cargo.toml").write_text('[workspace]\nresolver="2"\nmembers=' + json.dumps(members) + "\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root, check=True)
    print(root)


if __name__ == "__main__":
    main()
