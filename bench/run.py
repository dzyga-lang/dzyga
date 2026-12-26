#!/usr/bin/env python3
"""Compares compiled programs with the same programs in Rust.

    cargo build && python3 bench/run.py [path/to/dzyga]

Prints a table for README.md. Takes less than a minute. Needs `clang` and `rustc`.
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

FOLDER = Path(__file__).resolve().parent
PROGRAMS = ["fib", "collatz", "mandelbrot", "nbody", "sieve", "matrix", "blocks", "strings", "objects"]
RUNS = 12
# Blocks and the same program with `for`: blocks must not be slower.
TWIN = ("blocks", "blocks_for", "Dzyga")
# The second kind of Rust stops on overflow of integers, like Dzyga does.
KINDS = {
    "Dzyga": None,
    "Rust": ["rustc", "--edition", "2024", "-O"],
    "Rust with checks": ["rustc", "--edition", "2024", "-O", "-C", "overflow-checks=on"],
}


def build(dzyga, name, kind, output):
    rust = KINDS[kind]
    if rust is None:
        command = [dzyga, "build", "-o", output, FOLDER / f"{name}.dzg"]
    else:
        command = [*rust, "-o", output, FOLDER / f"{name}.rs"]
    subprocess.run(command, check=True)


def run(program, expected):
    """Processor time: other programs on the computer change it less than the time on the clock."""
    with tempfile.TemporaryFile() as out:
        process = subprocess.Popen([program], stdout=out)
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        answer = out.read()
    if process.returncode != 0 or answer != expected:
        sys.exit(f"{program}: exit code {process.returncode}, wrong answer {answer[:100]!r}")
    return usage.ru_utime + usage.ru_stime


def main():
    default = FOLDER.parent / "target/debug/dzyga"
    dzyga = Path(sys.argv[1] if len(sys.argv) > 1 else default).resolve()
    with tempfile.TemporaryDirectory() as folder:
        times = {}
        for name in PROGRAMS:
            for kind in KINDS:
                build(dzyga, name, kind, Path(folder) / f"{name} {kind}")
                times[name, kind] = []
        name, twin, kind = TWIN
        build(dzyga, twin, kind, Path(folder) / twin)
        times[twin, kind] = []
        # One after another, so that a busy moment does not spoil only one of them.
        for _ in range(RUNS):
            for name in PROGRAMS:
                expected = (FOLDER / f"{name}.out").read_bytes()
                for kind in KINDS:
                    times[name, kind].append(run(Path(folder) / f"{name} {kind}", expected))
                if name == TWIN[0]:
                    times[twin, "Dzyga"].append(run(Path(folder) / twin, expected))

    print("| Program | Dzyga, s | Rust, s | Rust with checks, s | To Rust | To Rust with checks |")
    print("|---|---|---|---|---|---|")
    for name in PROGRAMS:
        ours, rust, checked = (min(times[name, kind]) for kind in KINDS)
        print(
            f"| `{name}` | {ours:.3f} | {rust:.3f} | {checked:.3f} "
            f"| {ours / rust:.2f} | {ours / checked:.2f} |"
        )
    name, twin, kind = TWIN
    blocks, loops = min(times[name, kind]), min(times[twin, kind])
    print(f"\n`{name}` with `for` in the place of blocks: {loops:.3f} s, blocks take {blocks / loops:.2f} of it")


if __name__ == "__main__":
    main()
