# DAX user-defined functions

Sources: Microsoft Learn, [DAX user-defined functions](https://learn.microsoft.com/en-us/dax/best-practices/dax-user-defined-functions)
(syntax, parameter types and pass modes, naming, limits, the Model explorer's Functions node, TMDL
`function`), [DEFINE](https://learn.microsoft.com/en-us/dax/define-statement-dax) (`DEFINE
FUNCTION` in a query), the TMDL and TMSL object references on Learn (`function` objects:
`expression`, `description`, `isHidden`, `lineageTag`).
The round trips are BIcraft's writers read back by BIcraft's readers.

## Storage

A function is a model object of the `functions` collection (TMSL `model.functions[]`, TMDL
`function Name = …` in `definition/functions.tmdl`, the PBIX metadata's functions). BIcraft keeps
the collection as TMSL JSON in `SemanticModel.extra["functions"]`, so TMDL, TMSL and PBIX carry
it unchanged:

```
{"name": "Sales.AddTax", "expression": "(amount : NUMERIC, rate = 0.1) => amount * (1 + rate)",
 "description": "Adds the tax", "isHidden": false, "lineageTag": "…"}
```

The model needs compatibility level **1702** or higher: `function.add`, `function.set` and a
`tmdl.apply` that brings functions raise a lower level to 1702. Learn says functions are not
supported in a model without tables; `function.add` refuses one.

## Definition

`(parameters) => body`, every parameter `name [: type [subtype] [mode]] [= default]`:

| Part | Values | Notes |
|---|---|---|
| type | `AnyVal` (default), `Scalar`, `Table`, `AnyRef`, `CalendarRef`, `ColumnRef`, `MeasureRef`, `TableRef` | case-insensitive |
| subtype (Scalar) | `Variant`, `Int64`, `Decimal`, `Double`, `String`, `DateTime`, `Boolean`, `Numeric` | |
| mode | `val` (default: evaluated once, before the body) or `expr` (lazy: evaluated where the body uses it) | the `…Ref` types are `expr` |
| default | a DAX expression | a parameter with a default is optional |

Rules Learn states and BIcraft checks: 0 to 256 parameters; a name has letters, digits,
underscores and periods (namespaces; not first or last, no two in a row), no spaces, and is not
a DAX function or a reserved word; names are unique ignoring case; no recursion, direct or
mutual; no overloading.

A default expression cannot refer to another optional parameter (`default-uses-parameter`); its
type is checked at the calls that leave the argument out (Learn, page dated 2026-08-18).

## Commands

- `function.add {name, expression | body + parameters, description?, hidden?, force?}`,
  `function.set` (the part left out is kept: a new body keeps the parameters), `function.rename
  {name, new_name}` (calls in measures, columns, tables, row filters, calculation items and other
  functions follow: `calls_rewritten`), `function.remove {name, force?}` (refused while called).
  Each is one undo step.
- The definition is validated as the query `DEFINE FUNCTION Name = … EVALUATE {0}` against the
  model; its diagnostics are shifted back onto the definition (line and column).
- Call sites: the DAX binder knows the model's functions. A call with fewer arguments than the
  rightmost parameter without a default, or more than the parameters, is
  `wrong-argument-count`; a table where a scalar parameter is declared, or a scalar where a
  `Table` parameter is, is `argument-type`.
- Reference parameters: Learn says the `…Ref` types accept a reference to a column, a measure, a
  table or a calendar, are always passed `expr` and, unlike the value types, are never cast. So
  the argument must be a reference of the declared kind *written as such*, since
  it is inlined into the body as written. Any other argument is `argument-type`, whose message
  names the parameter, what it takes and what it got:

  | Type | Accepts | Refused (examples) |
  |---|---|---|
  | `ColumnRef` | a column, `'T'[C]` or `[C]` | a measure, a table, a calendar, `T[C] * 2`, `IF(…, T[C])`, `SELECTEDVALUE(T[C])` |
  | `MeasureRef` | a measure, `[M]` or `'T'[M]` | a column, a value, `CALCULATE([M])` |
  | `TableRef` | a table's name, `T` or `'T'` | `FILTER(T, …)`, `CALCULATETABLE(T)`, `{1}`, a column |
  | `CalendarRef` | the name of a calendar of the model (a table's `calendars`) | a table, a column |
  | `AnyRef` | any of the four | an expression or a value |

  A variable holds a value, so it is refused where a column, a measure, a table or a calendar is
  declared; `AnyRef` is left unchecked there. In a function's body, a parameter passed on to
  another function's reference parameter must be a reference parameter of the same kind, or one
  that may stand for it (`AnyRef`, an `expr` value); a `val` one is refused. A name that does not
  resolve is reported by the binder. A required reference parameter left empty (`F(, 1)`) is
  `argument-type`: there is nothing to refer to.
  Learn: the type of an `expr` argument is checked where the body uses the parameter, and one the
  body never uses is not evaluated. An argument of the wrong kind is therefore a warning, not an
  error, when the body does not name the parameter. The functions a query defines are checked the
  same way, and hide the model's of the same name. Read from Learn, not compared with Desktop.
- `function.references {name, parameter?}` lists the calls of a function (the model's DAX and the
  report-level measures), or the uses of a parameter in the definition, each with its object, line,
  column and text. `function.rename_parameter {name, parameter, new_name}` renames the
  declaration, the uses (a variable of the body that hides the parameter is left alone) and the
  `@param` tag of the description; the callers pass arguments by position. A name the body
  already uses is refused.
- `daxq.quick_query` writes the quick queries Learn lists for a function: `evaluate_function`,
  `define_function` (define and evaluate), `define_function_with_references` (the functions it
  calls, transitively, each before its callers), `define_functions` (all) and
  `define_new_function`. An optional parameter is left out; the others get an example: `1`,
  `"text"`, `TRUE()`, `DATE(2025, 1, 1)`, or the model's first number column, measure, table or
  calendar. Which arguments Desktop writes was not observed.
- Report-level measures (a PBIR report's `reportExtensions.json`) follow `function.rename` too;
  `function.rename` lists them in `report_calls_rewritten` (`{kind: "report measure", table,
  name}`) and the report is saved with the model.
- `model.validate` validates every function's definition against the current model, as
  `function.add` does: a function whose body no longer validates (a renamed column, a removed
  table) counts in `invalid_count` and is listed in `objects_with_diagnostics` as `{table: "",
  kind: "function", name, valid, diagnostics, result_type}`.
- The DAX query view's Update model (`dax.apply_define`) saves a `DEFINE FUNCTION Name = …` of
  the query: added, or replacing the function's definition (its other properties kept), validated
  like `function.add` (recursion refused, a name that is a DAX function refused). Without
  `measures` and `functions` every defined measure and function is applied; naming one list
  applies only the definitions it names. The `///` lines above a `FUNCTION` become its
  description; without them the description is kept. Functions are applied before measures, so a measure of
  the same query may call one. The view shows "Update model: Add new function" or "Overwrite
  function" over a `FUNCTION` line. Desktop's own lens over a `DEFINE FUNCTION` was not compared.

## Evaluation

BIcraft's evaluator expands calls before it compiles a measure or a query (`dax.evaluate`
accepts `DEFINE FUNCTION` too). A `val` argument becomes a variable bound once, before the
body (`VAR __udf1_0 = (arg) RETURN (body)`), so it has its argument's type (since 2026-12-21,
G205: `(amount : NUMERIC, rate : NUMERIC) => amount * (1 + rate)` called with 3 and 1 gives a
whole number; a type hint such as `NUMERIC` does not convert the argument, not compared with
Desktop); an `expr` argument replaces the parameter's name in
the body, so it is evaluated in the body's context, as Learn describes the two modes. A
reference argument is substituted as written, so `CALCULATE`, `ALL`, `VALUES` or
`SUMMARIZECOLUMNS` in the body act on the real column, measure or table (`'T'[C]` for a
`TableRef` parameter `t` written `t[C]` in the body). A missing
optional argument is its default (`BLANK()` without one), in which a parameter without a default
may be named.

Names keep their scopes in the expansion. A variable of the body that has a parameter's name hides
it from the end of its own definition to the end of its block: `(t) => VAR t = 2 RETURN t` is 2,
and the `t` in `VAR t = t + 1` is the parameter. An `expr` argument means what it means at the call:
a variable of the body whose name it reads is renamed in the expansion. The body's table names are
the model's: a variable of the caller that has one of those names is renamed too. Expansion stops after 128 nested rounds
and at 4 MiB of text.

## Doc comments

Learn documents a function with `///` lines: free text, `@param {TYPE} name - text` (an optional
parameter in brackets) and `@returns text`. They are the function's description. BIcraft reads them
in `crates/daxlang/src/user_functions.rs`: `dax.functions` lists the model's functions after the
catalog (category `User-defined`), with their signature and the comment's text.

## UI

In the formula bar, the DAX query view and the TMDL view, the call being typed shows the function's
signature with the parameter's text from its doc comment, and the pointer on a function's name
shows its signature and description; the functions the query defines come first, then the
model's, then DAX's. The formula bar's autocomplete lists the model's functions.

The Model explorer's Model tab lists **Functions (n)**: New function, then per function Quick
queries (a new tab of the DAX query view, run), Edit
function (the form with its definition in the DAX editor), Rename function, Rename parameter, Find
references, Delete function and
Script TMDL (to the TMDL view, [tmdl-view.md](tmdl-view.md)). Learn says Desktop cannot hide or
unhide a function in the UI; BIcraft keeps the TOM `isHidden` property through `function.set
{hidden}`.
