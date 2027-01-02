//! Row functions that look another table up, give a record or a list, or replace and split by a function
//! (G1044, G1045), over drawn tables, against the evaluator row by row.

use super::*;

/// Values equal in one way and not in another: case, kind of number, date or moment, offset.
const KEYS: &[&str] = &[
    "\"a\"",
    "\"A\"",
    "\"é\"",
    "\"É\"",
    "\"\"",
    "\"a-b\"",
    "\"k-7-x\"",
    "\"1\"",
    "null",
    "1",
    "Currency.From(1)",
    "0",
    "-0.0",
    "0.1",
    "2",
    "3",
    "#nan",
    "true",
    "#date(2026, 1, 5)",
    "#datetime(2026, 1, 5, 0, 0, 0)",
    "#time(1, 0, 0)",
    "#duration(0, 1, 0, 0)",
];
/// Values no cell holds: a column with one has no index.
const ODD: &[&str] = &[
    "Number.FromText(\"0.10\")",
    "123456789012345678",
    "123456789012345679",
    "error \"bad\"",
    "#datetimezone(2026, 1, 5, 10, 0, 0, 2, 0)",
    "#datetimezone(2026, 1, 5, 8, 0, 0, 0, 0)",
    "{1}",
    "[a = 1]",
];

/// A table literal of the columns `names`, each of texts, of numbers, of any plain value or of any value.
fn table(r: &mut Rng, names: &[&str], rows: usize) -> String {
    let kinds: Vec<usize> = names.iter().map(|_| r.below(5)).collect();
    let mut cells = |kind: usize| match kind {
        0 | 1 => r.pick(&KEYS[..9]).to_string(),
        2 => r.pick(&KEYS[8..17]).to_string(),
        3 => r.pick(KEYS).to_string(),
        _ if r.chance(12) => r.pick(ODD).to_string(),
        _ => r.pick(KEYS).to_string(),
    };
    let rows: Vec<String> = (0..rows)
        .map(|i| {
            let cells: Vec<String> = kinds.iter().map(|k| cells(*k)).collect();
            format!("{{{i}, {}}}", cells.join(", "))
        })
        .collect();
    let names: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    format!("#table({{\"i\", {}}}, {{{}}})", names.join(", "), rows.join(", "))
}

/// Rows of `O` for a row of `T`: found by the values of a column.
const LOOKUPS: &[&str] = &[
    "Table.AddColumn(T, \"x\", each O{[k = [a]]}[v])",
    "Table.AddColumn(T, \"x\", each O{[k = [a]]}?[v]?)",
    "Table.AddColumn(T, \"x\", each O{[k = [a], l = [b]]}?)",
    "Table.AddColumn(T, \"x\", each try O{[k = [a], nope = 1]} otherwise 0)",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = r[a]))",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = r[a]){0}?[v]?)",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each r[a] = [k] and [l] = r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = r[a] and [l] > r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [l] > r[b] and [k] = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.RowCount(Table.SelectRows(O, each [i] <= r[i] and [i] > r[i] - 5)))",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = Text.Upper(r[a]))[v])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = [l] and [k] = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [nope] = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = r[a] or [l] = r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = r[a] and [l] > r[b] or [k] = r[b] or [k] = \"A\")[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each ([k] = r[a] or [l] = r[a]) and [l] > r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [k] = r[a] or [l] > r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => try Table.SelectRows(O, each [k] = r[a] or [k] = r[nope])[i] otherwise -1)",
    "Table.AddColumn(T, \"x\", (r) => try Table.SelectRows(O, each [k] = r[nope])[i] otherwise -1)",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(Table.SelectRows(O, each [i] > 2), each [k] = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => List.Count(Table.SelectRows(W, each [k] = r[a])[i]))",
    "Table.AddColumn(T, \"x\", each if [i] < 9 then 0 else W{[i] - 1}[v])",
    "Table.SelectRows(T, (r) => not Table.IsEmpty(Table.SelectRows(O, each [k] = r[a])))",
    "Table.TransformColumns(T, {{\"b\", (v) => Table.SelectRows(O, each [k] = v)[i]}})",
    "Table.Group(T, {\"b\"}, {{\"x\", each Table.SelectRows(O, (o) => o[k] = [a]{0})[i]}, {\"n\", each Table.AddIndexColumn(_, \"n\")}})",
    "Table.AddColumn(Table.NestedJoin(T, {\"a\"}, O, {\"k\"}, \"j\"), \"x\", each Table.SelectRows([j], (o) => o[l] = [b])[i])",
    "Table.AddColumn(T, \"x\", (r) => List.Max(Table.SelectRows(R, each [name] = r[a] and [from] < r[i])[from]))",
    "Table.AddColumn(T, \"x\", (r) => Table.IsEmpty(Table.SelectRows(R, each r[a] = [name])))",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each Text.Lower([k]) = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each Text.From([k]) = Text.From(r[a]) and [l] = r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each r[a] = (if [k] is text then Text.Upper([k]) else [k])){0}?[v]?)",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each (if [k] = null then [l] else [k]) = r[a] or [l] = r[b])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.RowCount(Table.SelectRows(O, each Number.Mod([i], 7) * 2 = r[i])))",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each [i] + r[i] = 9)[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(O, each Text.From([i]) & Text.From([nope]) = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => let Text.Lower = (x) => x in Table.SelectRows(O, each Text.Lower([k]) = r[a])[i])",
    "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(Table.FirstN(O, r[i]), each Text.From([k]) = Text.From(r[a]))[i])",
];
/// The others count the same steps as the evaluator too.
const STEPS: &[&str] = &[
    "Table.SelectRows(T, each List.Contains(O[k], [a]))",
    "Table.AddColumn(T, \"x\", each List.PositionOf(O[k], [a]))",
    "Table.AddColumn(T, \"x\", each List.PositionOf(L, [b]))",
    "Table.AddColumn(T, \"x\", each List.PositionOf({\"a\", 1, -1, null, true}, [b]))",
    "Table.AddColumn(T, \"x\", each L{List.PositionOf(L, [a])})",
    "Table.AddColumn(T, \"x\", each L{[i]}?)",
    "Table.AddColumn(T, \"x\", each L{[a]})",
    "Table.AddColumn(T, \"x\", each P[p] & [a])",
    "Table.AddColumn(T, \"x\", each try P[nope] otherwise P[nope]?)",
    "Table.AddColumn(Table.NestedJoin(T, {\"a\"}, O, {\"k\"}, \"j\"), \"x\", each Table.RowCount([j]))",
    "Table.AddColumn(Table.NestedJoin(T, {\"a\"}, O, {\"k\"}, \"j\"), \"x\", each [j]{0}?[v]?)",
    "Table.AddColumn(Table.NestedJoin(T, {\"a\"}, O, {\"k\"}, \"j\"), \"x\", each List.Max([j][v]))",
    "Table.AddColumn(Table.NestedJoin(T, {\"a\"}, O, {\"k\"}, \"j\"), \"x\", each {[j][i], [b]})",
    "Table.AddColumn(T, \"x\", each [p = [a], q = [b] & \"!\", s = q])",
    "Table.AddColumn(T, \"x\", each {[a], [b], [i] * 2})",
    "Table.AddColumn(T, \"x\", each {})",
    "Table.AddColumn(T, \"x\", each try [b] * 2)",
    "Table.AddColumn(T, \"x\", each try List.Count([b], 1, 2))",
    "Table.AddColumn(T, \"x\", each let n = [b] in [p = n, q = L])",
    "Table.AddColumn(T, \"x\", each let n = [b] & \"-\", m = n in [p = n, q = m])",
    "Table.AddColumn(T, \"x\", each if [i] = 1 then null else [p = [a]])",
    "Table.ExpandRecordColumn(Table.AddColumn(T, \"x\", each [p = [a], q = [b] & \"!\"]), \"x\", {\"q\", \"p\", \"z\"}, {\"q\", \"p\", \"z\"})",
    "Table.ExpandRecordColumn(Table.AddColumn(T, \"x\", each try [b] * 2), \"x\", {\"HasError\", \"Value\", \"Error\"})",
    "Table.ExpandRecordColumn(Table.SelectRows(Table.AddColumn(T, \"x\", each try [b] & \"\"), each [i] > 3), \"x\", {\"Value\"}, {\"y\"})",
    "Table.ExpandListColumn(Table.AddColumn(T, \"x\", each {[a], [b]}), \"x\")",
    "Table.ExpandListColumn(Table.Sort(Table.AddColumn(T, \"x\", each {[a], [i]}), {{\"i\", Order.Descending}}), \"x\")",
    "Table.AddColumn(Table.AddColumn(T, \"x\", each [p = [a]]), \"y\", each [x][p])",
    "Table.Combine({Table.AddColumn(T, \"x\", each [p = [a]]), Table.AddColumn(T, \"x\", each {[a]})})",
    "Table.FromRecords(Table.TransformRows(T, each [p = [i], q = [b]]))",
    "Table.TransformRows(T, each [i] + [a])",
    "Table.TransformRows(T, (r) => Record.TransformFields(r, {{\"i\", each if r[i] > 5 then _ * 2 else _}}))",
    "Table.AddColumn(T, \"x\", (r) => Record.TransformFields(r, {{\"a\", each if r[i] > 5 then _ & \"!\" else _}}))",
    "Table.ExpandRecordColumn(Table.AddColumn(T, \"x\", each if [i] = 9 then null else if [i] = 20 then [b = 1, z = [b]] else Record.SelectFields(_, {\"i\", \"b\"})), \"x\", {\"i\", \"b\", \"z\"}, {\"p\", \"q\", \"z\"})",
    "Table.AddColumn(T, \"x\", each if [i] < 3 then Record.RemoveFields(_, \"i\") else [i])",
    "Table.AddColumn(T, \"x\", each Record.TransformFields(_, {{\"i\", each _ * 2}, {\"b\", Text.Upper}}))",
    "Table.AddColumn(T, \"x\", each Record.TransformFields(_, {\"a\", Text.Length}))",
    "Table.AddColumn(T, \"x\", (r) => Record.TransformFields(r, {{\"b\", each 5}, {\"b\", (x) => x + r[i]}}))",
    "Table.AddColumn(T, \"x\", each Record.TransformFields(_, {}))",
    "Table.AddColumn(T, \"x\", each Record.TransformFields(_, {{\"nope\", each _}}))",
    "Table.AddColumn(T, \"x\", each Record.TransformFields(_, {{\"i\", each let n = _ + 1 in if n > 9 then n else null}}))",
    "Table.AddColumn(T, \"x\", each Record.TransformFields(_, {{\"i\", (i as text) => i}}))",
    "Table.AddColumn(T, \"x\", each let n = [i] in Record.TransformFields([p = [a], q = n, r = p], {{\"p\", each n}, {\"q\", each _ & \"\"}}))",
    "Table.AddColumn(T, \"x\", each Record.TransformFields([p = [b] * 2, q = [i]], {{\"p\", each 1}, {\"q\", Text.From}}))",
    "Table.ExpandRecordColumn(Table.AddColumn(T, \"x\", each Record.TransformFields(_, {{\"a\", each _ = null}})), \"x\", {\"a\", \"b\"}, {\"p\", \"q\"})",
    "Table.FromRecords(Table.TransformRows(T, each Record.TransformFields(_, {{\"b\", Text.From}})))",
    "Table.TransformColumns(T, {{\"b\", each Record.TransformFields([p = _], {{\"p\", each _ & \"!\"}})}})",
    "Table.AddColumn(T, \"x\", each Record.AddField(Record.SelectFields(_, {\"b\"}), \"v\", if [i] > 5 then L else [i]))",
    "Table.AddColumn(T, \"x\", each if [a] = \"a\" then Record.FromList({[i]}, {\"n\"}) else Later)",
    "let Late = [n = 1] in Table.AddColumn(T, \"x\", each if [i] < 8 then Record.FromList({[i]}, {\"n\"}) else Late)",
    "Table.TransformColumns(T, {{\"b\", each [p = _]}})",
    "Table.ReplaceValue(T, each [a], each [b], Replacer.ReplaceValue, {\"b\", \"a\"})",
    "Table.ReplaceValue(T, null, each [i], Replacer.ReplaceValue, {\"a\", \"b\"})",
    "Table.ReplaceValue(T, each [a], \"z\", Replacer.ReplaceText, {\"b\"})",
    "Table.ReplaceValue(T, each if [i] > 7 then error \"o\" else [a], each if [i] > 4 then error \"n\" else 1, Replacer.ReplaceValue, {\"a\"})",
    "Table.ReplaceValue(T, each [i], each L, Replacer.ReplaceValue, {\"i\"})",
    "Table.ReplaceValue(T, each [a], each 1, (x, y, z) => if x = y then z else x, {\"b\"})",
    "Table.AddColumn(S, \"x\", each let p = Splitter.SplitTextByDelimiter(\"-\", QuoteStyle.None)([a]), q = List.Reverse(Splitter.SplitTextByDelimiter(\"7\", QuoteStyle.None)([a])) in Text.Combine({Text.Upper(p{0}?), \" \", q{0}?, p{1}?}))",
    "Table.AddColumn(T, \"x\", each let p = Text.Split([a], \"-\"), n = List.Count(p) in if n > 1 then p{n - 1} else p{1})",
    "Table.AddColumn(T, \"x\", each let p = {[a], [b]}, q = p in List.Max(p))",
    "Table.AddColumn(T, \"x\", each let p = {[a] & \"\", 1} in try p{1} otherwise 0)",
    "Table.AddColumn(Table.SelectRows(T, each Q[b] = 1), \"x\", (Q) => List.Count(List.Select({\"a\", 1, null}, each _ = Q[a])))",
    "Table.AddColumn(Table.SelectRows(T, each Q[b] = 1), \"x\", (Q) => let L = Q[b] in List.Transform({\"a\", 1}, each {_, L}))",
    "Table.AddColumn(T, \"x\", each Splitter.SplitTextByCharacterTransition({\"a\"..\"z\"}, {\"0\"..\"9\"})([b]))",
    "Table.AddColumn(S, \"x\", each Splitter.SplitTextByEachDelimiter({\"-\"}, null, true)([a]){1}?)",
    "Table.AddColumn(S, \"x\", each Splitter.SplitTextByPositions({0, 1})([a]){1})",
    "Table.AddColumn(T, \"x\", each Splitter.SplitTextByDelimiter(null)([a]){0})",
    "Table.AddColumn(T, \"x\", each Text.Select([a], {\"0\"..\"9\", \"a\"}))",
    "Table.AddColumn(T, \"x\", each Text.Remove([a], {\"a\"..\"f\", \"-\"}) & Text.Reverse([b]))",
    "Table.AddColumn(T, \"x\", each Text.Range([a], Text.PositionOf([a], \"-\") + 1, 1))",
    "Table.AddColumn(S, \"x\", each Text.PositionOf([a], \"a\", Occurrence.All))",
    "Table.AddColumn(T, \"x\", each Text.Combine(List.Transform(Text.Split([a], \"-\"), Text.Proper), \" \"))",
    "Table.AddColumn(T, \"x\", each Text.Combine(List.Transform(Text.Split([a], \"-\"), each _ & Text.From(P[n])), \" \"))",
    "Table.AddColumn(T, \"x\", (r) => List.Transform(Text.Split(r[a], \"-\"), each _ & r[b]))",
    "Table.AddColumn(T, \"x\", (r) => let _ = r[a] in List.Count(List.Select({_, 1}, each _ = 1)))",
    "Table.AddColumn(T, \"x\", each List.Count(List.Select({[a], [b], 1}, each _ = 1)))",
    "Table.AddColumn(T, \"x\", each List.First(List.Select({[a], [b]}, (v) => v), \"none\"))",
    "Table.AddColumn(T, \"x\", each List.Accumulate({{\"a\", \"1\"}, {\"-\", \"+\"}}, [a], (s, p) => Text.Replace(s, p{0}, p{1})))",
    "Table.AddColumn(T, \"x\", each List.Accumulate(L, 0, (s, v) => s + (if v is number then v else 1)) + [i])",
    "Table.AddColumn(T, \"x\", each #date(2020 + [i], 1 + Number.Mod([i], 12), 31))",
    "Table.AddColumn(T, \"x\", each Date.ToText([b], [Format = \"dd MMM yyyy\", Culture = \"de-DE\"]))",
    "Table.AddColumn(T, \"x\", each Date.ToText(#date(2026, 1, 1 + [i]), [Format = \"dd MMM yyyy\", Culture = \"de-DE\"]))",
    "Table.AddColumn(T, \"x\", each Character.FromNumber(60 + [i]) & Text.Insert([a], 1, \"#\"))",
    "Table.SplitColumn(S, \"a\", each {Text.Start(_, 1), Text.End(_, 1)}, {\"p\", \"q\"})",
    "Table.SplitColumn(S, \"a\", each {_, 1, L})",
    "Table.SplitColumn(S, \"a\", each {Text.Start(_, 1)}, {\"p\", \"q\"})",
    "Table.SplitColumn(S, \"a\", each {Text.Start(_, 1), 7}, {\"p\", \"q\"}, \"none\")",
    "Table.SplitColumn(S, \"a\", each Text.ToList(_), 2)",
    "Table.SplitColumn(S, \"a\", each List.Transform(Text.Split(_, \"-\"), Text.Upper))",
    "Table.SplitColumn(S, \"a\", each if _ = \"\" then _ & \"e\" else {_, 2}, {\"p\", \"q\"})",
    "Table.SplitColumn(S, \"a\", each {_ * 2}, {\"p\"})",
    "Table.SplitColumn(T, \"b\", each {_}, {\"p\", \"q\"})",
    "Table.SplitColumn(S, \"a\", Splitter.SplitTextByDelimiter(\"-\"), {\"p\", \"q\"}, null, ExtraValues.List)",
    "Table.SplitColumn(S, \"a\", Splitter.SplitTextByDelimiter(\"-\"), {\"p\"}, null, ExtraValues.List)",
    "Table.SplitColumn(S, \"a\", Splitter.SplitTextByDelimiter(\"-\"), {\"p\", \"q\"}, null, ExtraValues.Error)",
    "Table.SplitColumn(S, \"a\", Splitter.SplitTextByDelimiter(\"-\"), 3, null, ExtraValues.Error)",
    "Table.SplitColumn(S, \"a\", Splitter.SplitTextByDelimiter(\"-\"), 4, null, ExtraValues.List)",
];

/// Lists and tables of the query gone through for each row (`blocks::loops`), the steps counted the same.
const LOOPS: &[&str] = &[
    "each Text.Combine(List.Transform(Text.Split([a], \"-\"), Text.Proper), \" \")",
    "each Text.Combine(List.Transform(Text.Split([a], \"-\"), Text.Upper))",
    "each Text.Combine(List.Transform(Text.Split(Text.From([b]) & \"-x-\", \"-\"), each if _ = \"x\" then null else _ & Text.From(P[n])), \"+\")",
    "each Text.Combine(List.Transform(Text.Split([a], \"-\"), Text.Length), \" \")",
    "each try Text.Combine(List.Transform(Text.Split([a], \"-\"), each if _ = \"7\" then error \"no\" else _), \" \") otherwise \"e\"",
    "each Text.Combine(List.Transform(Text.Split([a], \"\"), Text.Proper), \" \")",
    "(r) => List.AnyTrue(List.Transform(L, each Text.Contains(r[a], _)))",
    "(r) => List.AnyTrue(List.Transform(K, each Text.Contains(r[a], _)))",
    "(r) => List.AllTrue(List.Transform(K, each Text.Contains(r[a], _) or _ = \"7\"))",
    "(r) => List.AnyTrue(List.Transform(K, (w) => Text.Contains(r[a], w, Comparer.OrdinalIgnoreCase)))",
    "(r) => List.AnyTrue(List.Transform({\"a\", \"7\"}, each Text.StartsWith(r[a], _) and r[i] > 4))",
    "(r) => List.Count(List.Select({\"A\", \"X\", \"É\", \"ß\", \"\"}, each Text.EndsWith(r[a], _, Comparer.OrdinalIgnoreCase)))",
    "(r) => List.Count(List.Select({\"A-B\", \"k\", null, \"É\"}, each Text.StartsWith(r[a], _, Comparer.OrdinalIgnoreCase)))",
    "each Text.Contains([a], \"C1\", Comparer.OrdinalIgnoreCase)",
    "each Text.Contains([a], [b], Comparer.OrdinalIgnoreCase)",
    "(r) => List.AnyTrue(List.Transform({}, each _))",
    "(r) => List.AnyTrue(List.Transform(L, each _ = r[a]))",
    "(r) => try List.AllTrue(List.Transform(L, each _ < r[a])) otherwise \"none\"",
    "(r) => List.MatchesAny(K, each Text.EndsWith(r[a], _))",
    "(r) => List.MatchesAll(L, each _ <> r[b])",
    "(r) => try List.MatchesAny(L, each _ < r[a]) otherwise 0",
    "Table.AddColumn(T, \"x\", each Record.Field(_, \"a\"))",
    "Table.AddColumn(T, \"x\", each Record.Field(_, \"nope\"))",
    "Table.AddColumn(T, \"x\", each Record.Field(_, if [i] > 5 then \"a\" else \"b\"))",
    "Table.AddColumn(T, \"x\", each try Record.Field(_, if [i] > 5 then \"a\" else \"nope\") otherwise 0)",
    "Table.AddColumn(T, \"x\", each try Record.Field(_, [a]) otherwise [i])",
    "Table.AddColumn(T, \"x\", each Record.FieldOrDefault(_, [a], [b]))",
    "Table.AddColumn(T, \"x\", each Record.FieldOrDefault(_, \"b\", try [nope] otherwise 1))",
    "Table.AddColumn(T, \"x\", each Record.FieldOrDefault(_, \"nope\"))",
    "Table.AddColumn(T, \"x\", each let n = \"i\" in Record.Field(_, n) + 1)",
    "(r) => List.First(List.Select(K, each Text.Contains(r[a], _)))",
    "(r) => List.First(List.Select(K, each Text.Contains(r[a], _)), r[b])",
    "(r) => List.First(List.Select(L, each _), \"none\")",
    "(r) => List.Last(List.Select(L, each _ = r[a] or _ = 1))",
    "(r) => List.Count(List.Select(L, each _ = r[a] or r[i] > 9))",
    "(r) => List.IsEmpty(List.Select(K, each Text.StartsWith(r[a], _)))",
    "(r) => let n = [z = r[i] * 2][z], m = Text.From(r[a]) in List.Count(List.Select(L, (v) => let u = v, w = {v, n} in u = m or w{1} > 30))",
    "(r) => let n = r[i] + 1 in List.MatchesAny({1, 2, 30}, (x) => List.MatchesAny({1, n}, (y) => let s = x + y in s = 32))",
    "(r) => let n = r[i] + 1 in {List.Count(List.Select({1, 2, 30}, (x) => n > x)), n}",
    "(r) => List.Count(List.Select({1, 2, 30}, (x) => (try x / r[a]) [HasError]))",
    "(r) => List.Count(List.Select({1, 2, 30}, (x) => Double(x) > r[i]))",
    "each List.AnyTrue(List.Transform({[a], [b]}, each _ = 1))",
    "each List.AnyTrue(List.Transform(L, each _ = 1))",
    "each let n = [a] in List.First(List.Select(K, each Text.Contains(n, _)))",
    "(r) => List.Sum(Table.SelectRows(R, each [from] <= r[i])[n])",
    "(r) => Table.SelectRows(R, each [from] <= r[i] and [to] >= r[i]){0}?[n]?",
    "(r) => Table.SelectRows(R, each [from] <= r[i] and r[i] <= [to]){0}[n]",
    "(r) => try Table.SelectRows(R, each [from] > r[i] and [to] <> null){0}[n] otherwise -1",
    "(r) => Table.RowCount(Table.SelectRows(R, each [name] <> r[a]))",
    "(r) => Table.SelectRows(R, each [from] > r[a])[n]{0}?",
    "(r) => Table.SelectRows(R, each [name] < r[a])[n]{0}?",
    "(r) => List.First(Table.SelectRows(R, each [nope] < r[a])[n])",
    "(r) => List.First(Table.SelectRows(R, each [from] < r[i])[nope])",
    "(r) => List.First(Table.SelectRows(R, each [from] < r[i])[nope]?)",
    "(r) => List.First(Table.SelectRows(R, each [from] < r[i])[n])",
    "(r) => Table.SelectRows(R, each [from] < r[i])[n]",
    "(r) => Table.SelectRows(R, each [from] < r[i]){1}?",
    "(r) => List.Count(Table.SelectRows(R, each [from] < _[to])[n])",
    "(r) => List.Count(Table.SelectRows(O, each [w]? <> r[b] and [l] > r[i])[k])",
    "(r) => let R = r[a] in List.Count(Table.SelectRows(R, each [from] < 1)[n])",
    "each let d = [i] in Table.SelectRows(R, each [from] <= d and [to] > d){0}?[name]?",
    "each Table.RowCount(Table.SelectRows(R, each [from] <= 5))",
];

/// Every step above over drawn tables: the values, the errors, in their cells or stopping the step, the
/// order and the types are the evaluator's; so are the steps counted, but where rows are found by a
/// value, which counts fewer.
#[test]
fn row_functions_over_drawn_tables_are_the_evaluators() {
    // `SEEDS=400` for a longer look
    let seeds: u64 = std::env::var("SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(12);
    let (mut compared, mut tables) = (0u64, 0u64);
    for seed in 1..=seeds {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let rows = [0, 1, 30, 45, 60][r.below(5)];
        let t = table(&mut r, &["a", "b"], rows);
        let texts: Vec<String> = (0..r.below(50))
            .map(|i| format!("{{{i}, {}}}", r.pick(&KEYS[..9])))
            .collect();
        let other = [0, 2, 9, 40][r.below(4)];
        let o = table(&mut r, &["k", "l", "v"], other);
        // rows of a number to another, some without one
        let ranges: Vec<String> = (0..r.below(12))
            .map(|n| {
                let from = r.pick(&["0", "1", "5", "7.5", "20", "null"]);
                let to = r.pick(&["4", "7", "19", "60", "null"]);
                format!("{{{from}, {to}, {}, {n}}}", r.pick(&KEYS[..9]))
            })
            .collect();
        let ranges = format!(
            "#table({{\"from\", \"to\", \"name\", \"n\"}}, {{{}}})",
            ranges.join(", ")
        );
        let names = format!(
            "T = {t}, S = #table({{\"i\", \"a\"}}, {{{}}}), O = {o}, W = Table.Buffer(Table.AddIndexColumn(O, \"w\")), \
             L = {{\"a\", 1, null, 0.1, \"a\", #date(2026, 1, 5)}}, K = {{\"7\", \"-\", \"c1\", \"é\"}}, Double = (x) => x * 2, \
             R = {ranges}, P = [p = \"p\", n = 1], Q = [a = \"a\", b = 1]",
            texts.join(", ")
        );
        let opts = culture(r.pick(CULTURES));
        for step in LOOKUPS {
            let query = format!("let {names}, Out = {step} in Out");
            let (columns, rows) = (run(&query, &opts, false), run(&query, &opts, true));
            assert_eq!(columns.value, rows.value, "seed {seed}: {step}\n{names}");
            assert_eq!(columns.loaded, rows.loaded, "seed {seed}: {step}\n{names}");
            compared += 1;
            tables += u64::from(rows.value.starts_with("table"));
        }
        for each in LOOPS {
            for of in ["T", "S"] {
                let of = if of == "S" {
                    "Table.AddColumn(S, \"b\", each [i])"
                } else {
                    of
                };
                let step = format!("Table.AddColumn({of}, \"x\", {each})");
                let got = same(&format!("let {names}, Out = {step} in Out"), &opts);
                compared += 1;
                tables += u64::from(got.value.starts_with("table"));
            }
        }
        for step in STEPS {
            let got = same(&format!("let {names}, Out = {step} in Out"), &opts);
            compared += 1;
            tables += u64::from(got.value.starts_with("table") || got.value.starts_with('{'));
        }
    }
    println!("{compared} queries compared, {tables} gave a table");
    assert!(tables * 2 > compared, "{tables} of {compared} gave a table");
}

/// Every value looked for among every value: found as `=` compares them, not-a-number never.
#[test]
fn every_value_is_found_as_equality_compares_it() {
    let rows = |name: &str| {
        let rows: Vec<String> = (0..KEYS.len() * 2)
            .map(|i| format!("{{{}, {i}}}", KEYS[i % KEYS.len()]))
            .collect();
        format!("#table({{\"{name}\", \"i\"}}, {{{}}})", rows.join(", "))
    };
    for each in [
        "(r) => Table.SelectRows(O, each [k] = r[a])[i]",
        "(r) => Table.SelectRows(O, each r[a] = [k] and [i] > 3)[i]",
        "each O{[k = [a], i = [i]]}?[i]?",
        "each {List.PositionOf(O[k], [a]), List.Contains(O[k], [a])}",
    ] {
        let query = format!(
            "let O = {}, T = {} in Table.AddColumn(T, \"x\", {each})",
            rows("k"),
            rows("a")
        );
        let opts = culture("en-US");
        let (columns, rows) = (run(&query, &opts, false), run(&query, &opts, true));
        assert_eq!(columns.value, rows.value, "{each}");
    }
}

/// A table looked up for each row is not gone through each time: the work is that of the rows found,
/// whether the workers or the evaluator (a function that reads what no worker has) look it up.
#[test]
fn rows_looked_up_by_a_value_are_not_gone_through() {
    let o = "O = Table.FromRecords(List.Transform({1..300}, each [k = \"c\" & Text.From(_), v = _]))";
    let t = "T = Table.FromRecords(List.Transform({1..400}, each [a = \"c\" & Text.From(Number.Mod(_ * 7, 320)), i = _]))";
    for each in [
        "each O{[k = [a]]}?[v]?",
        "(r) => Table.SelectRows(O, each [k] = r[a])[v]",
        "(r) => Table.SelectRows(O, each [k] = r[a] and [v] > r[i])[v]",
        "(r) => {Table.SelectRows(O, each [k] = r[a])[v], #shared[Q]?}",
        "(r) => Table.SelectRows(O, each [k] = r[a] or [v] = r[i] and [k] <> null)[v]",
        "(r) => Table.SelectRows(O, each Text.Upper([k]) = Text.Upper(r[a]))[v]",
        "(r) => Table.RowCount(Table.SelectRows(O, each [k] & \"-\" & Text.From([v]) = r[a] & \"-\" & Text.From(r[i])))",
        "(r) => {Table.SelectRows(O, each r[a] = Text.Lower([k]) and [v] > 3)[v], #shared[Q]?}",
    ] {
        let query = format!("let {o}, {t} in Table.AddColumn(T, \"x\", {each})");
        let opts = culture("en-US");
        let (columns, rows) = (run(&query, &opts, false), run(&query, &opts, true));
        assert_eq!(columns.value, rows.value, "{each}");
        assert!(
            columns.steps * 5 < rows.steps,
            "{each}: {} of {}",
            columns.steps,
            rows.steps
        );
    }
}

/// A record whose fields are changed by functions written there is made by the workers a field at a time; one that
/// reads the whole row, or changes a field there is not, is the evaluator's.
#[test]
fn a_record_with_changed_fields_is_written_field_by_field() {
    for (each, is) in [
        (
            "(r) => Record.TransformFields(r, {{\"i\", each if r[i] > 5 then _ * 2 else _}, {\"a\", Text.Upper}})",
            true,
        ),
        (
            "each Record.TransformFields([p = [i], q = [a]], {\"q\", each _ & \"!\"})",
            true,
        ),
        (
            "(r) => Record.TransformFields(r, {{\"i\", each Record.FieldCount(r)}})",
            false,
        ),
        ("(r) => Record.TransformFields(r, {{\"z\", each _}})", false),
    ] {
        let query = format!("{{#table({{\"i\", \"a\"}}, {{{{1, \"x\"}}}}), {each}}}");
        let opts = culture("en-US");
        let (main, shared) = parsed(&query, &opts).unwrap();
        let mut interp = eval::Interp::new(&opts, shared);
        let made = interp.eval(&main, &None).unwrap();
        let Value::List(made) = &made else {
            panic!("{made:?}")
        };
        let [Value::Table(t), f] = made.as_slice() else {
            panic!("{made:?}")
        };
        assert_eq!(eval::blocks::gives_fields(&mut interp, f, t), is, "{each}");
    }
}

/// A function of a merge's cell that the workers call (a number no double holds is not compiled) is given its table:
/// an error stays one, a value is that of the rows matched.
#[test]
fn a_function_of_a_merged_cell_is_given_its_table() {
    for f in [
        "_ + 123456789012345678",
        "_ + (not (123456789012345678 = _))",
        "try _ + 123456789012345678 otherwise \"none\"",
        "List.Sum(_[v]) + 123456789012345678",
        "{Table.RowCount(_), 123456789012345678}{0}",
    ] {
        for kind in 0..8 {
            let query = format!(
                "let L = Table.FromColumns({{List.Transform({{1..90}}, each Number.Mod(_, 7))}}, {{\"k\"}}), \
                 R = #table({{\"k\", \"v\"}}, {{{{1, 10}}, {{2, 20}}, {{2, 5}}, {{9, 1}}}}), \
                 J = Table.NestedJoin(L, {{\"k\"}}, R, {{\"k\"}}, \"n\", {kind}) in \
                 Table.TransformColumns(J, {{{{\"n\", each {f}}}}})"
            );
            assert!(
                same_but_steps(&query, &culture("en-US")).starts_with("table"),
                "{query}"
            );
        }
    }
}
