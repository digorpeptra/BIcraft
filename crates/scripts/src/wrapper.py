# BIcraft's wrapper around a Python script of Python.Execute (docs/formats/scripts.md).
# Run as `python -B wrapper.py FOLDER`: it reads the input tables FOLDER/inputs.csv lists as
# pandas data frames, runs FOLDER/script.py with them as variables, then writes every data
# frame the script leaves to FOLDER/out (frames.csv and one CSV file per frame).
import csv
import datetime
import math
import numbers
import os
import sys
import traceback

_bool = bool

def _null(v, pandas):
    if v is None:
        return True
    if isinstance(v, float) and math.isnan(v):
        return True
    try:
        r = pandas.isna(v)
    except (TypeError, ValueError):
        return False
    return isinstance(r, (bool, _bool)) and bool(r)


def _column(raw, kind, pandas):
    if kind == "text":
        return pandas.Series([v[1:] if v else None for v in raw], dtype=object)
    if kind == "int":
        if all(raw):
            return pandas.Series([int(v) for v in raw], dtype="int64")
        return pandas.Series([int(v) if v else None for v in raw], dtype="Int64")
    if kind == "float":
        return pandas.Series([float(v) if v else math.nan for v in raw], dtype="float64")
    if kind == "logical":
        if all(raw):
            return pandas.Series([v == "1" for v in raw], dtype="bool")
        return pandas.Series([(v == "1") if v else None for v in raw], dtype="boolean")
    if kind == "date":
        s = pandas.Series([v if v else None for v in raw], dtype=object)
        return pandas.to_datetime(s, format="%Y-%m-%d")
    if kind == "datetime":
        s = pandas.Series([v if v else None for v in raw], dtype=object)
        return pandas.to_datetime(s, format="%Y-%m-%dT%H:%M:%S.%f")
    if kind == "datetimezone":
        s = pandas.Series([v if v else None for v in raw], dtype=object)
        return pandas.to_datetime(s, format="%Y-%m-%dT%H:%M:%S.%f%z", utc=True)
    if kind == "time":
        return pandas.Series(
            [datetime.time.fromisoformat(v) if v else None for v in raw], dtype=object
        )
    raise ValueError("unknown column kind " + kind)


def _read(path, pandas):
    with open(path, newline="", encoding="utf-8") as f:
        rows = list(csv.reader(f))
    names, kinds, body = rows[0], rows[1], rows[2:]
    data = {}
    for i, (name, kind) in enumerate(zip(names, kinds)):
        data[name] = _column([r[i] if i < len(r) else "" for r in body], kind, pandas)
    return pandas.DataFrame(data, columns=names)


def _kind(s, pandas):
    t = pandas.api.types
    if isinstance(s.dtype, pandas.CategoricalDtype):
        s = s.astype(object)
    if t.is_bool_dtype(s.dtype):
        return "logical", s
    if t.is_integer_dtype(s.dtype):
        return "int", s
    if t.is_float_dtype(s.dtype):
        return "float", s
    if isinstance(s.dtype, pandas.DatetimeTZDtype):
        return "datetimezone", s
    if t.is_datetime64_any_dtype(s.dtype):
        return "datetime", s
    values = [v for v in s if not _null(v, pandas)]
    if not values:
        return "text", s
    if all(isinstance(v, (bool, _bool)) for v in values):
        return "logical", s
    if all(isinstance(v, numbers.Integral) and not isinstance(v, bool) for v in values):
        return "int", s
    if all(isinstance(v, numbers.Real) and not isinstance(v, bool) for v in values):
        return "float", s
    if all(isinstance(v, datetime.datetime) for v in values):
        if all(v.tzinfo is None for v in values):
            return "datetime", s
        if all(v.tzinfo is not None for v in values):
            return "datetimezone", s
        return "text", s
    if all(isinstance(v, datetime.date) for v in values):
        return "date", s
    if all(isinstance(v, datetime.time) for v in values):
        return "time", s
    return "text", s


def _cell(v, kind, pandas):
    if _null(v, pandas):
        return ""
    if kind == "logical":
        return "1" if v else "0"
    if kind == "int":
        return str(int(v))
    if kind == "float":
        return repr(float(v))
    if kind in ("datetime", "datetimezone", "date", "time"):
        return v.isoformat()
    return "s" + str(v)


def _write(frame, path, pandas):
    names, kinds, columns = [], [], []
    for i in range(frame.shape[1]):
        kind, s = _kind(frame.iloc[:, i], pandas)
        names.append(str(frame.columns[i]))
        kinds.append(kind)
        columns.append([_cell(v, kind, pandas) for v in s])
    with open(path, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, lineterminator="\n", quoting=csv.QUOTE_ALL)
        w.writerow(names)
        w.writerow(kinds)
        for row in zip(*columns):
            w.writerow(row)


def _main(folder):
    global _bool
    import numpy
    import pandas

    _bool = numpy.bool_

    csv.field_size_limit(2**31 - 1)
    scope = {"__name__": "__main__"}
    with open(os.path.join(folder, "inputs.csv"), newline="", encoding="utf-8") as f:
        for name, file in csv.reader(f):
            scope[name] = _read(os.path.join(folder, file), pandas)
    with open(os.path.join(folder, "script.py"), encoding="utf-8") as f:
        code = compile(f.read(), "script.py", "exec")
    try:
        exec(code, scope)
    except Exception as e:
        traceback.print_exception(type(e), e, e.__traceback__.tb_next)
        return 1
    out = os.path.join(folder, "out")
    frames = [(n, v) for n, v in scope.items() if isinstance(v, pandas.DataFrame)]
    with open(os.path.join(out, "frames.csv"), "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, lineterminator="\n", quoting=csv.QUOTE_ALL)
        for i, (name, frame) in enumerate(frames):
            file = str(i) + ".csv"
            _write(frame, os.path.join(out, file), pandas)
            w.writerow([str(name), file])
    return 0


if __name__ == "__main__":
    sys.exit(_main(sys.argv[1]))
