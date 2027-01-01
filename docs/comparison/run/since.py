#!/usr/bin/env python3
"""What changed between two versions of BIcraft, family by family, from runs where the two took turns.

  since.py --sets DIR --reports FILE --turns FILE... --out FILE

run.py --before EXE does it all. --sets: the folder t4/sets of a run of run.py, for the names of the questions; --reports: scripts/whole_report.py with
--before; --turns: scripts/two_versions.py over the models of --sets, a file whose name has `composed` for the questions put together at random.
Each figure is a sum of medians of three processes of each version, the caches of answers emptied. Slower families first.
"""

import argparse
import glob
import json
import os
import statistics

from report import FAMILY, REAL

COMPOSED = "questions put together at random"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--sets", required=True)
    p.add_argument("--reports", required=True)
    p.add_argument("--turns", nargs="+", required=True)
    p.add_argument("--out", required=True)
    a = p.parse_args()
    mid, families, lines, each = statistics.median, {}, [], []

    def add(family, before, now):
        x = families.setdefault(family, [0, 0.0, 0.0])
        x[0], x[1], x[2] = x[0] + 1, x[1] + before, x[2] + now

    named = {os.path.basename(f)[: -len(".json")]: json.load(open(f)) for f in glob.glob(os.path.join(a.sets, "*", "*.json")) if "composed" not in f}
    drawn = {os.path.basename(f)[: -len(".json")]: json.load(open(f)) for f in glob.glob(os.path.join(a.sets, "*composed*", "*.json"))}
    for f in a.turns:
        for m in json.load(open(f)):
            runs = m["runs"]
            if not runs["now"] or not runs["before"]:
                continue
            of = lambda k, b: mid(r[k] for r in runs[b])
            count, name = len(runs["now"][0]["again"]), m["model"]
            composed = "composed" in os.path.basename(f)
            asked = (drawn if composed else named)[name]["queries"]
            assert len(asked) == count, (name, count, len(asked))
            lines.append((name, runs))
            add("loading, to the first answer" + (", 1 million rows" if composed else ""), of("answered", "before"), of("answered", "now"))
            for i, q in enumerate(asked):
                times = lambda k, b: mid(r[k][i] for r in runs[b])
                family = COMPOSED if composed else REAL if name in ("flights", "scenes", "weather") else FAMILY[q["kind"]]
                add(family, times("again", "before"), times("again", "now"))
                for what, k in (("again and again", "again"), ("the first time", "each")):
                    each.append((times(k, "now") - times(k, "before"), what, q["id"] + (", 1 million rows" if composed else ""), q["kind"], times(k, "before"), times(k, "now")))
                add("the first time each question is asked" + (", put together at random" if composed else ""), times("each", "before"), times("each", "now"))
    for r in json.load(open(a.reports)):
        page = lambda b, part, at: mid((x["open_s"] if at == 0 else 0) + x["moments_s"][at] for x in r[part][f"{b} {'file' if part == 'opened' else 'memory'}"])
        add("a report's file opened from the disk, its page answered", page("before", "opened", 0), page("bicraft", "opened", 0))
        add("a report's data loaded again, its page answered", page("before", "loaded", 0), page("bicraft", "loaded", 0))
        for i in range(1, 4):
            add("a click on a slicer, the first ones after opening", page("before", "opened", i), page("bicraft", "opened", i))
            add("a click on a slicer, asked again and again", mid(r["settled"]["before"][i]), mid(r["settled"]["bicraft"][i]))
    md = ["# The version before and this one", "",
          "Seconds, added up, on 4 threads: the two versions by turns, on the same machine, over the same rows. Under a tenth either way is noise here. Slower first.", "",
          "| What | Measures | Before | Now | Now for 1 before |", "|---|---:|---:|---:|---:|"]
    for family, (n, before, now) in sorted(families.items(), key=lambda x: -x[1][2] / x[1][1]):
        md.append(f"| {family} | {n} | {before:.3f} | {now:.3f} | {now / before:.2f} |")
    for what in ("again and again", "the first time"):
        md += ["", f"## The questions that lost the most, asked {what}", "", "Milliseconds, the median of three processes of each version.", "",
               "| Question | Before | Now |", "|---|---:|---:|"]
        md += [f"| {i}: {kind} | {b * 1e3:.1f} | {n * 1e3:.1f} |" for _, w, i, kind, b, n in sorted(each, reverse=True) if w == what][:16]
    open(a.out, "w").write("\n".join(md) + "\n")


if __name__ == "__main__":
    main()
