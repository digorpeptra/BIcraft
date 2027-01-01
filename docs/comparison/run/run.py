#!/usr/bin/env python3
"""BIcraft beside DuckDB, Polars and DataFusion, run again from nothing. Linux; 4 cores, 16 GB of memory.

  python3 run.py --work DIR [--source BICRAFT] [--rows 1000000] [--seed N] [--threads 4] [--quick]
                 [--before BICRAFT-CLI]

1. builds BIcraft and its bench from the source (Rust; a checkout of BIcraft: the one that holds this file, or --source);
2. installs the three others, at the versions of scripts/requirements.txt, in a Python environment of DIR;
3. draws a seed, once BIcraft is built, unless one is given;
4. draws the tables of seventeen models from it, asks every question of the four engines, by turns, and compares every answer;
5. does the same over three real public data sets, downloaded from where they are published (1 GB);
6. opens three reports of one page over these real sets, clicks their slicers and loads their data again;
7. writes DIR/report/tables.md and DIR/report/questions.md (every DAX beside its SQL).

--rows: rows of the largest table of a drawn model. --quick: 100,000 rows, no real set but the smallest: does it work here?
--before: an earlier bicraft-cli, beside this one by turns over the same rows, in DIR/report/since.md; in no comparison with the others.
What is measured already in DIR is not measured again. Nothing else should run on the machine meanwhile.
"""

import argparse
import os
import random
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.join(HERE, "scripts")


def call(*args, cwd=None):
    print("+", *args, flush=True)
    done = subprocess.run([str(x) for x in args], cwd=cwd, check=False)
    if done.returncode:
        sys.exit(f"run.py: ended by {args[0]} ({done.returncode})")


def checkout(given):
    """The sources of BIcraft: those that hold this file, unless others are given."""
    at = os.path.abspath(given or HERE)
    while not os.path.exists(os.path.join(at, "xtask", "src", "open_bench.rs")):
        up = os.path.dirname(at)
        if up == at or given:
            sys.exit("run.py: no sources of BIcraft here; name them with --source (git clone https://github.com/digorpeptra/BIcraft)")
        at = up
    return at


def lend(source):
    """The bench reads its scripts in this folder of the sources."""
    to = os.path.join(source, "oracles", "open-bench")
    for folder, _, names in os.walk(SCRIPTS):
        for name in names:
            if name.endswith(".pyc"):
                continue
            path = os.path.join(folder, name)
            other = os.path.join(to, os.path.relpath(path, SCRIPTS))
            if os.path.exists(other) and open(other, "rb").read() != open(path, "rb").read():
                sys.exit(f"run.py: {other} is there already and is another file; use a fresh checkout with --source")
            os.makedirs(os.path.dirname(other), exist_ok=True)
            shutil.copyfile(path, other)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--work", required=True)
    p.add_argument("--source")
    p.add_argument("--rows", type=int, default=1_000_000)
    p.add_argument("--seed", type=int)
    p.add_argument("--threads", type=int, default=4)
    p.add_argument("--quick", action="store_true")
    p.add_argument("--before")
    a = p.parse_args()
    if sys.platform != "linux":
        sys.exit("run.py: Linux only (it empties the page cache and reads the memory of a process there)")
    missing = [t for t in ("cargo", "curl", "taskset", "dd") if not shutil.which(t)]
    if missing:
        sys.exit(f"run.py: missing: {', '.join(missing)}")
    os.environ["PYTHONDONTWRITEBYTECODE"] = "1"  # (nothing is left beside the scripts)
    rows = 100_000 if a.quick else a.rows
    source, work = checkout(a.source), os.path.abspath(a.work)
    lend(source)
    os.makedirs(work, exist_ok=True)
    call("cargo", "build", "--release", "-p", "bicraft-cli", "-p", "xtask", cwd=source)
    target = os.path.join(os.environ.get("CARGO_TARGET_DIR") or os.path.join(source, "target"), "release")
    xtask, own = (os.path.join(target, n) for n in ("xtask", "bicraft-cli"))
    kept = os.path.join(work, "seed")
    if a.seed is not None:
        open(kept, "w").write(str(a.seed))
    elif not os.path.exists(kept):
        open(kept, "w").write(str(random.SystemRandom().randrange(100_000, 1_000_000)))
    seed = open(kept).read().strip()
    print("seed", seed, flush=True)

    # (the data and the environment are those of every number of threads)
    here = os.path.join(work, f"t{a.threads}")
    os.makedirs(here, exist_ok=True)
    os.makedirs(os.path.join(work, "data"), exist_ok=True)
    if not os.path.exists(os.path.join(work, "venv")):
        call(sys.executable, "-m", "venv", os.path.join(work, "venv"))
    for shared in ("data", "venv"):
        if not os.path.lexists(os.path.join(here, shared)):
            os.symlink(os.path.join(work, shared), os.path.join(here, shared))

    def measure(folder, *more):
        call(xtask, "open-bench", "set", "--work", folder, "--bin", own, "--threads", a.threads, *more, cwd=source)

    real = ["flights"] if a.quick else ["flights", "scenes", "weather"]
    measure(here, "--set", seed, "--rows", rows)
    measure(here, "--set", seed, "--rows", min(rows, 1_000_000), "--questions", "composed")
    for name in real:
        measure(here, "--set", name)
    # (loading alone: the commands that import every column are written beside the files; no result of a set is touched)
    files = here + "-files"
    os.makedirs(files, exist_ok=True)
    for shared in ("data", "venv"):
        if not os.path.lexists(os.path.join(files, shared)):
            os.symlink(os.path.join(work, shared), os.path.join(files, shared))
    models = [m[: -len(".json")] for m in sorted(os.listdir(os.path.join(here, "sets", f"{seed}-{rows}"))) if m != "wide.json"]
    measure(files, "--set", seed, "--rows", rows, "--only", ",".join(models), "--files-only")
    for name in real:
        measure(files, "--set", name, "--files-only")
    folders = [os.path.join(work, "data", f"{m}-{seed}-{rows}") for m in models] + [os.path.join(work, "data", n, "whole") for n in real]
    python = os.path.join(work, "venv", "bin", "python")
    call(python, os.path.join(SCRIPTS, "loading.py"), *folders, "--bin", own, "--threads", a.threads, "--out", os.path.join(here, "loading.json"))
    before = ["--before", os.path.abspath(a.before)] if a.before else []
    call(python, os.path.join(SCRIPTS, "whole_report.py"), os.path.join(work, "data"), "--bin", own, "--threads", a.threads, "--only", ",".join(real),
         "--out", os.path.join(here, "reports.json"), *before)
    call(sys.executable, os.path.join(HERE, "report.py"), work, "--out", os.path.join(work, "report"))
    if a.before:
        def turns(of, name):
            call(python, os.path.join(SCRIPTS, "two_versions.py"), *of, "--bin", f"now={own}", "--bin", f"before={before[1]}", "--threads", a.threads,
                 "--out", os.path.join(here, name))

        turns(folders, "turns.json")
        # (the same folders, when the rows are as many: their questions are then the composed ones)
        small = min(rows, 1_000_000)
        every = [m[: -len(".json")] for m in sorted(os.listdir(os.path.join(here, "sets", f"{seed}-{small}-composed"))) if m != "wide.json"]
        measure(files, "--set", seed, "--rows", small, "--questions", "composed", "--only", ",".join(every), "--files-only")
        turns([os.path.join(work, "data", f"{m}-{seed}-{small}") for m in every], "turns-composed.json")
        call(sys.executable, os.path.join(HERE, "since.py"), "--sets", os.path.join(here, "sets"), "--reports", os.path.join(here, "reports.json"),
             "--turns", os.path.join(here, "turns.json"), os.path.join(here, "turns-composed.json"), "--out", os.path.join(work, "report", "since.md"))


if __name__ == "__main__":
    main()
