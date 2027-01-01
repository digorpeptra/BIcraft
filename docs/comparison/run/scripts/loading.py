"""Loading alone: every column of every table, from Parquet files in the page cache to the data in memory.

  loading.py DIR... --bin bicraft-cli [--threads 4] [--rounds 3] --out FILE

DIR is a folder `cargo xtask open-bench set --files-only` made. One process of one engine at a time, the order turned at each round;
neither the start of the process nor the import of a library is in anybody's time. BIcraft imports the tables, relates them and counts
the rows of each; what it goes on with by itself afterwards is written beside (`rest_cpu_s`, seconds of processor), since the first
questions would otherwise pay for it.
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
CPUS = os.cpu_count() or 1
ENGINES = ["bicraft", "duckdb", "polars", "datafusion"]


def pinned(threads):
    return ["taskset", "-c", f"{CPUS - threads}-{CPUS - 1}"]


def peak_mb(pid):
    with open(f"/proc/{pid}/status") as f:
        return next(int(line.split()[1]) / 1024 for line in f if line.startswith("VmHWM:"))


def busy(pid):
    """Seconds of processor a process has used, by all its threads."""
    return time.clock_gettime((~pid << 3) | 2)


class BIcraft:
    """`bicraft-cli mcp`, spoken to on its standard input."""

    def __init__(self, binary, threads):
        env = {**os.environ, "BICRAFT_AGGREGATIONS": "0", "BICRAFT_TABLE_CACHE": "off", "BICRAFT_SCAN_THREADS": str(threads)}
        self.p = subprocess.Popen([*pinned(threads), binary, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, env=env, text=True)
        self.n = 0
        self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "0"}})
        self.p.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')

    def request(self, method, params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        for line in self.p.stdout:
            said = json.loads(line)
            if said.get("id") == self.n:
                return said["result"]
        raise RuntimeError("bicraft-cli ended")

    def command(self, command, params):
        said = self.request("tools/call", {"name": "run_command", "arguments": {"command": command, "params": params}})
        if said.get("isError"):
            raise RuntimeError(said["content"][0]["text"][:400])
        return said.get("structuredContent")

    def still(self):
        """Waits until the session does nothing more by itself; the seconds of processor it took."""
        begun = last = busy(self.p.pid)
        quiet = 0
        while quiet < 5:
            time.sleep(0.1)
            now = busy(self.p.pid)
            quiet, last = quiet + 1 if now - last < 0.005 else 0, now
        return last - begun


def rows_of_each(folder):
    asked = []
    for t in json.load(open(os.path.join(folder, "tables.json"))):
        dax = t["columns"][0].get("dax", "")
        asked.append(f"\"{t['name']}\", COUNTROWS({dax.rsplit('[', 1)[0] if dax else t['title']})")
    return f"EVALUATE ROW({', '.join(asked)})"


def own(folder, binary, threads):
    commands = json.load(open(os.path.join(folder, "every.json")))
    s = BIcraft(binary, threads)
    t = time.perf_counter()
    for c in commands:
        s.command(c["command"], c["params"])
    s.command("dax.evaluate", {"query": rows_of_each(folder)})
    out = {"s": time.perf_counter() - t}
    out["rest_cpu_s"] = s.still()
    out["peak_mb"] = peak_mb(s.p.pid)
    s.p.stdin.close()
    s.p.wait()
    return out


def other(folder, name, threads):
    env = {**os.environ, "BENCH_THREADS": str(threads)}
    p = subprocess.run([*pinned(threads), sys.executable, os.path.join(HERE, "unseen.py"), "serve", name, folder],
                       input="", capture_output=True, env=env, text=True)
    if p.returncode or not p.stdout:
        raise RuntimeError((p.stderr or f"ended by {p.returncode}")[-400:])
    said = json.loads(p.stdout.splitlines()[0])
    return {"s": said["load_s"], "peak_mb": said["peak_mb"]}


def whole(folder, to):
    """The same files in a folder that says every column is read."""
    os.makedirs(to, exist_ok=True)
    for f in os.listdir(folder):
        if f != "columns.json" and not os.path.lexists(os.path.join(to, f)):
            os.symlink(os.path.abspath(os.path.join(folder, f)), os.path.join(to, f))
    tables = json.load(open(os.path.join(folder, "tables.json")))
    json.dump([c["name"] for t in tables for c in t["columns"]], open(os.path.join(to, "columns.json"), "w"))
    return to


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("dirs", nargs="+")
    p.add_argument("--bin", required=True)
    p.add_argument("--threads", type=int, default=4)
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--out", required=True)
    a = p.parse_args()
    results = []
    for given in a.dirs:
        given = given.rstrip("/")
        # (a real set's folder is SET/whole)
        name = os.path.basename(os.path.dirname(given)) if os.path.basename(given) == "whole" else os.path.basename(given)
        folder = whole(given, given + "-every")
        for f in os.listdir(folder):
            if f.endswith(".parquet"):
                with open(os.path.join(folder, f), "rb") as x:
                    while x.read(1 << 24):
                        pass
        runs, failed = {n: [] for n in ENGINES}, {}
        for i in range(a.rounds):
            at = i % len(ENGINES)
            for n in ENGINES[at:] + ENGINES[:at]:
                if n in failed:
                    continue
                try:
                    runs[n].append(own(folder, a.bin, a.threads) if n == "bicraft" else other(folder, n, a.threads))
                except (RuntimeError, OSError) as e:
                    failed[n] = str(e)
        said = {n: {"error": failed[n]} if n in failed else
                {"median_s": statistics.median(r["s"] for r in runs[n]), "runs_s": [r["s"] for r in runs[n]],
                 "peak_mb": max(r["peak_mb"] for r in runs[n]), "rest_cpu_s": max(r.get("rest_cpu_s", 0) for r in runs[n])} for n in ENGINES}
        results.append({"model": name, "threads": a.threads, "loading": said})
        print(name, {n: round(v["median_s"], 3) if "median_s" in v else v["error"][:80] for n, v in said.items()}, flush=True)
        json.dump(results, open(a.out, "w"), indent=1)


if __name__ == "__main__":
    main()
