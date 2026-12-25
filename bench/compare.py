#!/usr/bin/env python3
"""Compares Dzyga with Rust, Ruby and Python, each in several modes.

    cargo build --release && python3 bench/compare.py [--full] [path/to/dzyga]

Prints tables of processor time, time on the clock and memory. The programs are the ones that
`run.py` uses with less work, because the slowest mode would need minutes. `--full` does all the
work and leaves only what compiles to machine code. A mode that this computer does not have is left out.
Other interpreters: RUBY=... PYTHON=...
"""

import os
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

FOLDER = Path(__file__).resolve().parent
# What to replace in the text of a program to make its work smaller.
LESS = {
    "fib": [(r"\(38\)", "(32)")],
    "collatz": [(r"1_000_000", "100_000")],
    "mandelbrot": [(r"\b1500\b", "400")],
    "nbody": [(r"1_000_000", "40_000")],
    "sieve": [(r"(TIMES\b.*= )10", r"\g<1>1")],
    "matrix": [(r"(SIZE\b.*= )300", r"\g<1>200"), (r"(TIMES\b.*= )8", r"\g<1>1")],
}
RUSTC = ["rustc", "--edition", "2024"]
FASTEST = ["-C", "opt-level=3", "-C", "target-cpu=native", "-C", "lto=fat", "-C", "codegen-units=1"]
# At least this many runs, and more while they fit in this many seconds.
RUNS, SECONDS, MOST = 3, 2.0, 25


def works(command):
    try:
        return subprocess.run(command, capture_output=True).returncode == 0
    except OSError:
        return False


def clang(folder, name, flags):
    """`dzyga build` always gives `-O2`: this stands for `clang` and puts other flags instead."""
    real = shutil.which("clang")
    path = folder / f"clang-{name}"
    path.write_text(
        '#!/bin/bash\nargs=()\nfor a in "$@"; do\n'
        f'  if [ "$a" = -O2 ]; then args+=({flags}); else args+=("$a"); fi\ndone\n'
        f'exec "{real}" "${{args[@]}}"\n'
    )
    path.chmod(0o755)
    return {"DZYGA_CLANG": str(path)}


def modes(dzyga, folder, full):
    """Name, ending of the source, how to build (or None) with its variables, how to run."""
    build = lambda source, output: [dzyga, "build", "-o", output, source]
    rust = lambda *flags: lambda source, output: [*RUSTC, *flags, "-o", output, source]
    found = [
        ("Dzyga `run`", "dzg", None, {}, [dzyga, "run"]),
        ("Dzyga `build`, `-O0`", "dzg", build, clang(folder, "0", "-O0"), None),
        ("Dzyga `build` (`-O2`)", "dzg", build, {}, None),
        ("Dzyga `build`, `-O3 -mcpu=native`", "dzg", build, clang(folder, "3", "-O3 -mcpu=native"), None),
        ("Rust, no optimization", "rs", rust(), {}, None),
        ("Rust `-O`", "rs", rust("-O"), {}, None),
        ("Rust `-O`, overflow checks", "rs", rust("-O", "-C", "overflow-checks=on"), {}, None),
        ("Rust `-O3`, native, LTO", "rs", rust(*FASTEST), {}, None),
    ]
    ruby = os.environ.get("RUBY", "ruby")
    for name, flags in [("Ruby", []), ("Ruby `--yjit`", ["--yjit"]), ("Ruby `--zjit`", ["--zjit"])]:
        if works([ruby, *flags, "-e", "0"]):
            found.append((name, "rb", None, {}, [ruby, *flags]))
    python = os.environ.get("PYTHON", sys.executable)
    if works([python, "-c", "0"]):
        found.append(("Python", "py", None, {"PYTHON_JIT": "0"}, [python]))
        if works([python, "-c", "import sys; sys.exit(not sys._jit.is_available())"]):
            found.append(("Python, JIT", "py", None, {"PYTHON_JIT": "1"}, [python]))
    return [mode for mode in found if not full or mode[4] is None]


def run(command, variables):
    with tempfile.TemporaryFile() as out:
        start = time.perf_counter()
        process = subprocess.Popen(command, stdout=out, env={**os.environ, **variables})
        _, status, usage = os.wait4(process.pid, 0)
        clock = time.perf_counter() - start
        process.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        answer = out.read()
    if process.returncode != 0:
        sys.exit(f"{command}: exit code {process.returncode}")
    # Bytes on macOS, kilobytes on Linux.
    memory = usage.ru_maxrss / (2**20 if sys.platform == "darwin" else 2**10)
    return usage.ru_utime + usage.ru_stime, clock, memory, answer


def main():
    args = [arg for arg in sys.argv[1:] if arg != "--full"]
    full = "--full" in sys.argv
    dzyga = Path(args[0] if args else FOLDER.parent / "target/release/dzyga").resolve()
    results = {}
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        kinds = modes(dzyga, folder, full)
        for program, changes in LESS.items():
            answers = {}
            for name, ending, build, variables, start in kinds:
                text = (FOLDER / f"{program}.{ending}").read_text()
                for old, new in [] if full else changes:
                    text, count = re.subn(old, new, text)
                    assert count, f"{program}.{ending}: no {old}"
                source = folder / f"{program}.{ending}"
                source.write_text(text)
                command = [*(start or []), source]
                if build:
                    command = [folder / "program"]
                    subprocess.run(build(source, command[0]), check=True, env={**os.environ, **variables})
                    run(command, {})  # macOS checks a new file at the first start.
                runs = []
                while len(runs) < RUNS or (
                    len(runs) < MOST and sum(one[1] for one in runs) < SECONDS
                ):
                    runs.append(run(command, variables))
                answers[name] = {one[3] for one in runs}
                results[name, program] = [min(one[i] for one in runs) for i in range(3)]
                print(program, name, results[name, program], file=sys.stderr, flush=True)
            expected = {(FOLDER / f"{program}.out").read_bytes()} if full else answers[kinds[0][0]]
            for name, got in answers.items():
                if got != expected:
                    sys.exit(f"{program}, {name}: {got}, expected {expected}")
    print(platform.platform())
    titles = ["Processor time, ms", "Time on the clock, ms", "Memory at the peak, MB"]
    for index, title in enumerate(titles):
        print(f"\n{title}:\n\n| | " + " | ".join(f"`{program}`" for program in LESS) + " |")
        print("|---" * (len(LESS) + 1) + "|")
        for name, *_ in kinds:
            cells = (results[name, program][index] for program in LESS)
            shown = (f"{x:.1f}" if index == 2 else f"{x * 1000:.0f}" for x in cells)
            print(f"| {name} | " + " | ".join(shown) + " |")


if __name__ == "__main__":
    main()
