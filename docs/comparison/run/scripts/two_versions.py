"""Two versions of BIcraft by turns on one machine, over the same rows and questions.

  two_versions.py DIR [DIR...] --bin now=bicraft-cli --bin before=bicraft-cli [--rounds 3] [--threads 4] [--ask 3] --out FILE

DIR is the folder of a model that `cargo xtask open-bench set --files-only` made (its Parquet files, load.json, ask.json, tables.json).
Each round is a new process of each version, the order turned. What is kept of it:

  answered  the seconds from the first command of load.json to the first answer
  each      every question once, right after that
  again     every question again, --ask times each, the answers kept being dropped before: the median

A question refused, or past 30 seconds, counts 30. The two versions must give the same answers, to the bit: a question whose answers
differ is named. ../since.py makes the table.
"""

import argparse
import hashlib
import json
import os
import statistics
import time

import loading

LIMIT = 30.0


def answered(s, dax):
    """The seconds of an answer, and what it says."""
    t = time.perf_counter()
    try:
        said = s.command("dax.evaluate", {"query": dax, "max_rows": 1_000_000, "timeout_ms": int(LIMIT * 1000)})
    except RuntimeError as e:
        return LIMIT, f"refused: {e}"
    took = time.perf_counter() - t
    return took, hashlib.sha256(json.dumps([r["rows"] for r in said["results"]]).encode()).hexdigest()


def one(folder, binary, threads, runs):
    """A process of one version: its times, and its answers."""
    commands = json.load(open(os.path.join(folder, "load.json")))
    asked = json.load(open(os.path.join(folder, "ask.json")))
    s = loading.BIcraft(binary, threads)
    try:
        t = time.perf_counter()
        for c in commands:
            s.command(c["command"], c["params"])
        loaded = time.perf_counter() - t
        firsts = [answered(s, q) for q in asked]
        s.still()
        again, last = [], []
        for q in asked:
            times = []
            for _ in range(runs):
                s.command("dax.clear_cache", {})
                took, said = answered(s, q)
                times.append(took)
            again.append(statistics.median(times))
            last.append(said)
    finally:
        s.p.stdin.close()
        s.p.wait()
    return {"answered": loaded + firsts[0][0], "each": [x[0] for x in firsts], "again": again}, [[x[1] for x in firsts], last]


def model(folder):
    """`flights` for data/flights/whole, `ledger` for data/ledger-935102-1000000."""
    at = os.path.abspath(folder)
    name = os.path.basename(at)
    return os.path.basename(os.path.dirname(at)) if name == "whole" else name.split("-")[0]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("dirs", nargs="+")
    p.add_argument("--bin", action="append", required=True)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--threads", type=int, default=4)
    p.add_argument("--ask", type=int, default=3)
    p.add_argument("--out", required=True)
    a = p.parse_args()
    versions = [b.split("=", 1) for b in a.bin]
    if sorted(v[0] for v in versions) != ["before", "now"]:
        p.error("--bin now=EXE --bin before=EXE")
    results = []
    for folder in a.dirs:
        # (every version finds the files in memory)
        for root, _, files in os.walk(folder):
            for f in files:
                if f.endswith(".parquet"):
                    with open(os.path.join(root, f), "rb") as x:
                        while x.read(1 << 24):
                            pass
        runs, said = {name: [] for name, _ in versions}, []
        for i in range(a.rounds):
            for name, binary in versions[:: 1 if i % 2 == 0 else -1]:
                took, answers = one(folder, binary, a.threads, a.ask)
                runs[name].append(took)
                said += answers
        unlike = [i for i, of in enumerate(zip(*said)) if len(set(of)) > 1]
        results.append({"model": model(folder), "runs": runs, "unlike": unlike})
        json.dump(results, open(a.out, "w"), indent=1)
        mid = {n: round(sum(statistics.median(x) for x in zip(*(r["again"] for r in of))), 3) for n, of in runs.items()}
        print(model(folder), "seconds of its questions:", mid, *([f"ANSWERS DIFFER: questions {unlike}"] if unlike else []), flush=True)


if __name__ == "__main__":
    main()
