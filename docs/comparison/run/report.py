"""The tables of a run, from what `cargo xtask open-bench set`, scripts/loading.py and scripts/whole_report.py wrote.

  report.py DIR --out FOLDER     DIR holds t4/, t1/ (one folder for each number of threads); writes FOLDER/tables.md
                                 and FOLDER/questions.md, the questions of the largest number of
                                 threads, each with its DAX and the SQL that counted for each engine

A question refused, stopped or not answered in 30 seconds counts 30 seconds for that engine. One whose answers differ between
engines has no time for anybody and is named. "The fastest other" is the least time of the three on each line: no engine, since it
changes from line to line. First and behind are by more than a tenth.
"""

import argparse
import glob
import json
import os
import statistics

OTHERS = ["duckdb", "polars", "datafusion"]
ENGINES = ["bicraft", *OTHERS]
NAMES = {"bicraft": "BIcraft", "duckdb": "DuckDB", "polars": "Polars", "datafusion": "DataFusion"}
LIMIT, LEVEL = 30.0, 1.1
# what an import can prepare
PREPARED = ("card: sum, average, rows", "distinct count")
COLD = [("first", "a file opened cold, to the first answer"), ("other", "then a question on other columns"), ("again", "the first question again")]

# what somebody sees of each kind of question, in a report
GROUP = "a group that is no column: made from a text or a time by the question itself"
FAMILIES = {
    "cards": "card: sum, average, rows|distinct count",
    "charts and tables by one to four columns": "by one column|by two columns|by three columns|by four columns|two facts|every table joined, most of them filtered|"
        "inactive relationship|members through both directions|many to many|a dimension reached by two ways|under a parent|blanks counted|"
        "least, largest, average|standard deviation|ratio of two sums|measures three deep|members without a row|"
        "the least text and the average length|SUMX of a product|SUMX with RELATED|SUMX of an IF|SUMX of a FILTER",
    "the same under slicers": "list slicer|range slicer|two slicers|all but some values|not blank|a condition on one table or another|two ranges, a box on a map",
    "matrices with totals": "matrix with its totals",
    "last year, year to date, running totals": "last year|year to date|running total|running total by month and its share|rolling 28 days|last value of the month",
    "how many different customers, products…, in a chart": "distinct count by a column|distinct count by month|members of one fact that another has, or lacks",
    "rankings and top 10": "rank|rank among some members|top 10 filter|table by many values, largest first|a page deep in a ranking|the three best of each group|"
        "filter on a measure|groups kept by their count, the largest",
    "shares, medians, averages of averages": "share of the total|average per member|median, percentile|rows above the average of their group|how many members have n rows",
    "search box": "text that contains|text that does not contain|text looked for in an identifier",
    "long tables, the first 500 rows": "table of columns of many values",
    "30 to 90 measures in one table": "30 to 90 measures at once",
    "one order or customer looked up by its number": "one identifier, added up|one identifier, its rows|one identifier, every column of its rows",
    "lists of rows": "detail rows|rows past a number|largest rows|largest rows under a slicer|a page deep in a list of rows",
    GROUP: "by the first letters of a text|by a text in upper case|by a piece between two marks|by the hour of a moment|by the domain of an address",
}
FAMILY = {kind: family for family, kinds in FAMILIES.items() for kind in kinds.split("|")}
REAL = "the questions written for the three real sets"


class Line:
    """One thing asked of every engine: seconds of each, and why one has none."""

    def __init__(self, part, model, size, id_, kind, dax=""):
        self.part, self.model, self.size, self.id, self.kind, self.dax = part, model, size, id_, kind, dax
        self.s, self.sql, self.why, self.limits, self.peak = {}, {}, {}, set(), {}
        # (answered by BIcraft from what its import made, no row read)
        self.prepared = False

    def take(self, engine, said, seconds, sql=None):
        self.sql[engine] = sql
        if said.get("answer") == "different":
            self.why[engine] = "another answer"
        elif str(said.get("error", "")).startswith("no text"):
            self.why[engine] = "no text"
        elif said.get("error") or said.get("over_s") is not None or seconds is None:
            self.why[engine] = str(said.get("error") or "stopped at 30 s")[:160]
            self.s[engine] = LIMIT
            self.limits.add(engine)
        else:
            self.s[engine] = seconds

    @property
    def counts(self):
        return all(e in self.s for e in ENGINES)

    @property
    def fastest(self):
        return min((self.s[e], e) for e in OTHERS)

    @property
    def verdict(self):
        best = self.fastest[0]
        return "first" if self.s["bicraft"] * LEVEL <= best else "level" if self.s["bicraft"] <= best * LEVEL else "behind"


def of_model(path):
    d = json.load(open(path))
    name = d["about"]["set"]
    seed, _, rest = name.partition("-")
    size = f"{int(rest.split('-')[0]) / 1e6:g} M" if seed.isdigit() else "real"
    composed = name.endswith("composed")
    out = []
    for q in d["queries"]:
        part = "questions"
        if composed:
            part = "composed, a column of the query" if "DEFINE" in q["dax"] and "COLUMN" in q["dax"].split("EVALUATE")[0] else "composed, the others"
        lines = [(part, "median_s")] if composed else [("lists of rows" if q.get("list") else part, "median_s"), ("first runs", "once_s")]
        for what, key in lines:
            x = Line(what, d["kind"], size, q["id"], q["kind"], q["dax"])
            for e in ENGINES:
                v = q["systems"].get(e) or {"error": "not asked"}
                x.take(e, v, v.get(key), v.get("sql"))
                x.peak[e] = v.get("peak_mb") or 0
            # (a drawn question of another kind that scans no row reads the rows another way)
            may = q["kind"] in PREPARED or not seed.isdigit()
            x.prepared = may and (q.get("path") or {}).get("rows_scanned") == 0
            out.append(x)
    x = Line("loading" + (" (composed)" if composed else ""), d["kind"], size, "loading", "the columns the questions name, to the first answer")
    for e in ENGINES:
        v = d["loading"].get(e) or {"error": "not loaded"}
        x.take(e, v, v.get("median_s"))
        x.peak[e] = max(v.get("peak_mb") or 0, (d.get("answering_peak_mb") or {}).get(e) or 0)
    out.append(x)
    for q in (d.get("cold") or {}).get("queries") or []:
        for key, what in COLD:
            if key not in (q["systems"].get("bicraft") or {}):
                continue
            x = Line(what, d["kind"], size, q["id"], q["kind"], q["dax"])
            for e in ENGINES:
                v = dict(q["systems"].get(e) or {"error": "not opened"})
                of = v.get(key) or {}
                v.update({k: of[k] for k in ("error", "over_s") if of.get(k) is not None})
                x.take(e, v, of.get("median_s"), v.get("sql"))
            # (DuckDB has two ways to a file, its own and the Parquet files: the faster one counts)
            v = q["systems"].get("duckdb-parquet") or {}
            s = (v.get(key) or {}).get("median_s")
            if s is not None and not v.get("error") and v.get("answer") != "different" and s < x.s.get("duckdb", LIMIT):
                x.s["duckdb"], x.sql["duckdb"] = s, v.get("sql")
                x.why.pop("duckdb", None)
            out.append(x)
    return out, d["about"]


def of_loading(path):
    out = []
    for m in json.load(open(path)):
        model, _, rest = m["model"].partition("-")
        size = f"{int(rest.split('-')[-1]) / 1e6:g} M" if rest else "real"
        x = Line("loading every column", model, size, "loading", "every column of every table")
        for e in ENGINES:
            v = m["loading"][e]
            x.take(e, v, v.get("median_s"))
            x.peak[e] = v.get("peak_mb") or 0
        out.append(x)
    return out


def seconds(s):
    return f"{s:.1f}" if s >= 10 else f"{s:.2f}"


def ms(s):
    return f"{s * 1e3:.0f}" if s >= 0.1 else f"{s * 1e3:.1f}"


def head(names, md, words=1):
    """The head of a table whose first `words` columns are words, the others figures."""
    md.append("| " + " | ".join(names) + " |")
    md.append("|" + "---|" * words + "---:|" * (len(names) - words))


ORDER = ["loading", "questions", "lists of rows", "loading every column", "first runs", *(w for _, w in COLD), "loading (composed)",
         "composed, a column of the query", "composed, the others"]


def tables(threads, lines, md):
    md += [f"## {threads} thread{'s' if threads > 1 else ''}", "", "Seconds, added up over the lines.", ""]
    head(["What", "Rows", "Lines", *NAMES.values(), "The fastest other of each line", "First", "Level", "Behind"], md)
    groups = {}
    for x in lines:
        if x.counts:
            groups.setdefault((x.part, x.size), []).append(x)
    sizes = sorted({s for _, s in groups}, key=lambda s: (s == "real", float(s.split()[0]) if s != "real" else 0))

    def row(what, size, of):
        n = lambda v: sum(x.verdict == v for x in of)
        cell = lambda e: seconds(sum(x.s[e] for x in of)) + (f" ({k} at 30 s)" if (k := sum(e in x.limits for x in of)) else "")
        md.append(f"| {what} | {size} | {len(of)} | {' | '.join(map(cell, ENGINES))} | {seconds(sum(x.fastest[0] for x in of))} | {n('first')} | {n('level')} | {n('behind')} |")

    for part in ORDER:
        for size in sizes:
            if (part, size) in groups:
                row(part, size, groups[part, size])
    for size in sizes:
        of = [x for p in ORDER[:3] for x in groups.get((p, size), [])]
        if of:
            row("**loading, questions and lists**", size, of)
    for _, part in COLD:
        of = [x for s in sizes for x in groups.get((part, s), [])]
        if of and len({x.size for x in of}) > 1:
            row(f"{part}, both", "together", of)
    asked = [s for s in sizes if any((p, s) in groups for p in ORDER[:3])]
    top = [x for x in lines if x.counts and x.part in ORDER[:3] and x.size in asked[-2:]]
    if len({x.size for x in top}) > 1:
        row("**the same, both**", "together", top)
        if any(x.limits for x in top):
            row("the same without the lines that somebody did not finish", "together", [x for x in top if not x.limits])
    md.append("")
    head(["Most memory a process held, GB", "Rows", *NAMES.values()], md)
    for size in sizes:
        of = [x for x in lines if x.size == size and x.peak and x.part in ORDER[:3]]
        if of:
            most = [max(of, key=lambda x: x.peak[e]) for e in ENGINES]
            md.append(f"| loading, then answering | {size} | " + " | ".join(f"{x.peak[e] / 1024:.2f} ({x.model})" for x, e in zip(most, ENGINES)) + " |")
        every = [x for x in lines if x.size == size and x.part == "loading every column"]
        if every:
            md.append(f"| loading every column | {size} | " + " | ".join(f"{max(x.peak[e] for x in every) / 1024:.2f}" for e in ENGINES) + " |")
    md.append("")
    ratio = [x.fastest[0] / x.s["bicraft"] for x in lines if x.counts and x.part in ORDER[1:3]]
    if ratio:
        md += [f"Questions and lists of rows: on the line in the middle, the fastest other takes {statistics.median(ratio):.2f} times BIcraft's time.", ""]
    ready = [x for x in lines if x.counts and x.prepared and x.part in ORDER[1:3]]
    if ready:
        md += [f"{len(ready)} of these questions BIcraft answers from what its import made, without reading a row (counts, totals): "
               + ", ".join(f"{NAMES[e]} {seconds(sum(x.s[e] for x in ready))} s" for e in ENGINES) + ". They are in the totals above.", ""]
    late = sorted((x for x in lines if x.counts and x.verdict == "behind"), key=lambda x: x.fastest[0] - x.s["bicraft"])
    md += [f"### Where BIcraft is behind, {threads} thread{'s' if threads > 1 else ''}: {len(late)} lines, the most time lost first", ""]
    head(["Where", "What", "Asked", *(n + ", ms" for n in NAMES.values()), "Times"], md, 3)
    for x in late:
        cells = " | ".join("30 s, stopped" if e in x.limits else ms(x.s[e]) for e in ENGINES)
        md.append(f"| {x.model}, {x.size} | {x.part} | {x.id}: {x.kind} | {cells} | {x.s['bicraft'] / x.fastest[0]:.2f} |")
    apart = [x for x in lines if x.why and x.part != "first runs"]
    md += ["", f"### Stopped, refused or answered otherwise, {threads} thread{'s' if threads > 1 else ''}", ""]
    md += [f"- {x.model}, {x.size}, {x.part}, {x.id} ({x.kind}): " + "; ".join(f"{NAMES[e]}: {w}" for e, w in x.why.items()) for x in apart] or ["None."]
    md.append("")


def families(threads, lines, md):
    """The questions and lists of rows by what they are in a report. The parts add up to the totals of `tables`."""
    asked = [x for x in lines if x.counts and x.part in ORDER[1:3]]
    top = {s for s in sorted({x.size for x in asked}, key=lambda s: (s == "real", s))[-2:]}
    groups = {}
    for x in asked:
        if x.size in top:
            groups.setdefault(REAL if x.size == "real" else FAMILY[x.kind], []).append(x)
    md += [f"## The questions by what they are in a report, {threads} thread{'s' if threads > 1 else ''}", "",
           "Seconds, added up; the questions and the lists of rows of the totals above.", ""]
    head(["In a report", "Questions", *NAMES.values(), "First", "Level", "Behind"], md)
    for family in [*FAMILIES, REAL]:
        of = groups.get(family)
        if of:
            cell = lambda e: seconds(sum(x.s[e] for x in of)) + (f" ({k} at 30 s)" if (k := sum(e in x.limits for x in of)) else "")
            md.append(f"| {family} | {len(of)} | {' | '.join(map(cell, ENGINES))} | " + " | ".join(str(sum(x.verdict == v for x in of)) for v in ("first", "level", "behind")) + " |")
    md.append("")


def reports(threads, path, md):
    """What scripts/whole_report.py measured: medians, and between brackets the least and the most."""
    md += [f"## A report of one page, opened, clicked, loaded again, {threads} thread{'s' if threads > 1 else ''}", "",
           "Seconds, the median and, between brackets, the least and the most. DuckDB has two files, its own and Parquet: the faster in the middle counts, and is named. Answered: the figures of the eight visuals are ready; nobody draws them here.", ""]
    mid = statistics.median
    told = lambda v: f"{mid(v):.3f} ({min(v):.3f} to {max(v):.3f})"
    for r in json.load(open(path)):
        md += [f"### {r['report']}: eight visuals, the slicer is {r['slicer']}", ""]
        head(["Moment", *NAMES.values()], md)
        clicks = r["moments"][1:]

        def best(part, take):
            """{engine: (seconds, note)}, the faster of its files."""
            out = {}
            for e in ENGINES:
                of = {k: [take(x) for x in v] for k, v in r[part].items() if k.split()[0] == e and v}
                if of:
                    k = min(of, key=lambda k: mid(of[k]))
                    out[e] = told(of[k]) + (" own file" if k == "duckdb file" else ", Parquet" if k == "duckdb parquet" else "")
            return out

        def row(what, of):
            md.append(f"| {what} | " + " | ".join(of.get(e, "none") for e in ENGINES) + " |")

        row("file opened from the disk, page answered", best("opened", lambda x: x["open_s"] + x["moments_s"][0]))
        for i, c in enumerate(clicks):
            row(f"then click {i + 1}, {c}", best("opened", lambda x: x["moments_s"][i + 1]))
        row("data loaded again (every column)", best("loaded", lambda x: x["open_s"]))
        row("data loaded again, page answered", best("loaded", lambda x: x["open_s"] + x["moments_s"][0]))
        for i, c in enumerate(clicks):
            row(f"then click {i + 1}, {c}", best("loaded", lambda x: x["moments_s"][i + 1]))
        for i, m in enumerate(r["moments"]):
            row(f"asked again and again: {'the page without a click' if i == 0 else 'click on ' + m}", {e: told(v[i]) for e, v in r["settled"].items() if e in ENGINES})
        size = lambda b: f"{b / 1e6:.0f} MB"
        row("file on the disk", {e: ", ".join(size(b) + (" own" if k == "duckdb file" else " Parquet" if k == "duckdb parquet" else "") for k, b in r["disk_bytes"].items() if k.split()[0] == e) for e in ENGINES})
        for part, what in (("opened", "most memory, file opened and clicked"), ("loaded", "most memory, data loaded and clicked")):
            row(what, {e: f"{max(x['peak_mb'] for k, v in r[part].items() if k.split()[0] == e for x in v) / 1024:.2f} GB" for e in ENGINES})
        ways = {e: ", ".join(w["way"] for w in r["ways"].get(f"{e} memory", [])) for e in OTHERS}
        md += ["", "Visuals: " + "; ".join(r["visuals"]) + ".", "",
               "How each answered the page and each click in memory, its fastest way: " + "; ".join(f"{NAMES[e]}: {w}" for e, w in ways.items()) + ".", "",
               "Refused, ended or unlike BIcraft's: " + ("; ".join([f"{k}: {v}" for k, v in r["failed"].items()] + r["notes"]) or "none") + ".", ""]


def questions(lines, md):
    md += ["# Every question: its DAX, and for each engine the text of SQL that counted", ""]
    done = set()
    for x in lines:
        if not x.dax or x.part == "first runs" or (x.dax, x.size) in done or x.part in (COLD[1][1], COLD[2][1]):
            continue
        done.add((x.dax, x.size))
        md += [f"## {x.id}, {x.size}: {x.kind}", "", "```dax", x.dax.strip(), "```", ""]
        texts = {}
        for e in OTHERS:
            texts.setdefault(x.sql.get(e) or "(none)", []).append(NAMES[e])
        for text, who in texts.items():
            md += [", ".join(who) + ":", "", "```sql", text.strip(), "```", ""]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("dir")
    p.add_argument("--out", required=True)
    a = p.parse_args()
    md, every, about = [], [], None
    folders = [f for f in glob.glob(os.path.join(a.dir, "t[0-9]*")) if os.path.basename(f)[1:].isdigit()]
    for own in sorted(folders, key=lambda f: -int(os.path.basename(f)[1:])):
        lines = []
        for f in sorted(glob.glob(os.path.join(own, "sets", "*", "*.json"))):
            found, about = of_model(f)
            lines += found
        if os.path.exists(f := os.path.join(own, "loading.json")):
            lines += of_loading(f)
        threads = int(os.path.basename(own)[1:])
        if os.path.exists(f := os.path.join(own, "reports.json")):
            reports(threads, f, md)
        if lines:
            tables(threads, lines, md)
            families(threads, lines, md)
            # (the questions asked with the most threads: those asked with fewer are of the same kinds)
            every = every or lines
    if about is None:
        raise SystemExit(f"{a.dir}: no result")
    kept = {k: v for k, v in about["versions"].items() if k in ("python", "pyarrow", *ENGINES)}
    versions = ", ".join(v if k == "bicraft" else f"{k} {v}" for k, v in kept.items())
    said = ["# Tables of a run", "", f"Machine: {about['cpu']}, {about['memory_gb']:g} GB. Versions: {versions}.", ""]
    os.makedirs(a.out, exist_ok=True)
    open(os.path.join(a.out, "tables.md"), "w").write("\n".join(said + md) + "\n")
    asked = []
    questions(every, asked)
    open(os.path.join(a.out, "questions.md"), "w").write("\n".join(asked) + "\n")
    print(os.path.join(a.out, "tables.md"))


if __name__ == "__main__":
    main()
