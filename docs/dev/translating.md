# Translating the interface

BIcraft's interface is written in English and French in the code. Every other language is one file,
`crates/ui/lang/<tag>.json`, that anyone can edit on GitHub without building anything. A phrase
without a translation shows in English, so a file is useful from its first line.

| File | What it is |
|---|---|
| [`crates/ui/lang/template.json`](../../crates/ui/lang/template.json) | every phrase, without a translation; written by `cargo xtask lang` |
| [`crates/ui/lang/fr.json`](../../crates/ui/lang/fr.json) | the French, written by `cargo xtask lang` from the code: read it, do not edit it |
| `crates/ui/lang/<tag>.json` | a language, edited by its translators |
| [`docs/terms/<tag>.json`](../terms/template.json) | the table of terms of each language: one word per term, checked in every phrase |
| `WORDS` in [`crates/view/src/page.html`](../../crates/view/src/page.html) | the words of the HTML viewer, one line per phrase in all the languages |

The files are JSON: BIcraft already reads it, GitHub shows and edits it, and every translation
tool imports it. Each phrase is on a line of its own, so a change shows as one line.

## Edit a file

The file opens with its header:

```json
"language": "de",
"name": "Deutsch",
"state": "automatic",
"reviewed_by": "",
"reviewed_on": "",
```

Then come the phrases. Write the translation in `to`; leave the other keys as they are:

```json
{"en": "Close {name}", "note": "button; in app; keep {name}", "to": "{name} schließen"},
{"en": "Group", "context": "Grouper", "note": "in canvas", "to": "Gruppieren"},
{"en": "{n} rows", "en_one": "{n} row", "note": "in data_view; keep {n}", "to": {"one": "{n} Zeile", "other": "{n} Zeilen"}},
```

- **`{name}`, `{n}`** are filled in by the app. Keep each one, spelled the same, wherever your
  language wants it in the sentence.
- **`note`** says what the phrase is (a button, a tooltip, a check box, the hint of an empty box),
  the modules of `crates/ui/src/` it comes from, and the parameters to keep.
- **`context`** is there when the same English needs two translations; it is the French of that
  meaning (`Groupe`, the noun; `Grouper`, the verb), or a few words in English when the French is
  the same too (`Square`: `Carré`, the shape; `power of 2`, the number).
- **A box or a list inside a sentence** (`Every {n} min`; the note says so) stands where its `{…}`
  is, and your words are written around it, in the order your language wants: `alle {n} Min.`,
  `定期的に {n} 分ごと`. Keep the boxes in the order of the English, and at least one word before the
  first one when the English has some: it names the choice.
- **A phrase that counts** has one translation per plural form of the language, as the
  [Unicode CLDR](https://www.unicode.org/cldr/charts/latest/supplemental/language_plural_rules.html)
  names them: `one` and `other` in German, `other` alone in Japanese, `one`, `few`, `many` and
  `other` in Polish. The `one` form may write the number in words and leave `{n}` out.
- **An empty `to`** is not translated yet and shows in English. Leave it empty rather than guess.
- **Spaces and punctuation** at the ends of a phrase are part of it. Use your language's own
  quotation marks, colons and ellipsis (`…`).
- **Short is better** on a button or a ribbon group: German and French run about a third longer than
  English, and a label that does not fit wraps or is cut.
- **Command names, file formats and languages** (DAX, M, Power Query, PBIX, TMDL, Power BI) are
  not translated.

Translate the meaning of the English. Do not copy another product's translations: only the
established terms below are shared, and a term is a word, not a sentence.

Words that Power BI writes into files or shows inside visuals (`(Blank)`, `Total`, automatic titles)
are not here: they follow [formats/locales.md](../formats/locales.md).

## Terms

A term is said one way everywhere: a reader who learnt that a bookmark is an `indicador` must not
meet a `marcador` elsewhere. [`docs/terms/<tag>.json`](../terms/template.json) is the table of a language:

```json
{"en": "bookmark", "note": "", "to": "indicador", "source": "https://learn.microsoft.com/…"},
{"en": "partition", "note": "", "to": "partición", "said": ["partici"], "source": ""},
{"en": "step", "note": "", "to": "ステップ", "source": "", "apart": ["Apply the script to the model, as one undo step"]},
```

- **`to`** is the word. Readers of a Power BI report already know the names of its parts in their
  language: use the public page that has it (Microsoft Learn exists in most languages: open the English
  page and change the language in its address) and give its address in **`source`**. A term without a
  page is a proposal: `source` stays empty.
- **`said`** is what a phrase holds, when `to` alone would miss a plural or a declension: the beginning
  the forms share, or each form. One of them must be in the translation, in any case.
- **`apart`** lists the phrases, by their English (then ` [context]` when they have one), that rightly say
  it another way: *measure* the verb, a script applied "in one step".
- `template.json` holds the terms themselves, their other English forms (`also`: *axes*), the phrases
  apart in every language, and the `names` a term may be part of (Power Query).

`cargo xtask lang --check`, in the gate, reads every phrase: when its English holds a term, its
translation must hold the term's word. The longest term counts, so *visual calculation* is not a
*visual*; parameters, code and capitals (`{query}`, `table.set_partition`, `MEASURE`) are not read. A new
phrase that uses another word fails with the phrase and the word expected: correct the phrase, or set it
apart when the English word means something else there. To start a language, copy a table and
translate it.

## The engine's messages

The engine, the command line and MCP speak English, and so do the long descriptions of the commands: technical tools do, and agents read it.
They are not to be translated. The window knows the engine's sentences by their
English, in `crates/ui/src/engine_phrases.rs`, and says them in its language; the phrases are in the
catalogue files like the others (`in engine_phrases`). To add one, write the engine's sentence with its
values named, and its French:

```rust
("table `{table}` has no column `{name}`", "la table “{table}” n'a pas de colonne “{name}”"),
```

- `{n}`, `{n2}` and `{max}` hold numbers, written as the language does; `{at}` a line and a column (`1:5`).
- `{why}` holds another of these messages. When it is not known, the whole message stays English.
- `{detail}`, or a name that ends so, holds one too, or the words of a server or the system, which stay
  as they are.
- Any other parameter is a name, a path or a value, kept as it is.

A message that follows no phrase shows in English. `cargo xtask messages`, in the gate, fails on a phrase
the engine no longer writes, and a test runs a session of everyday mistakes
(`crates/ui/src/tests/engine_mistakes.txt`) and wants each message said in every language. The code in square
brackets after a DAX error (`[unknown-column]`) is not translated.

## Keys, numbers and dates

- A shortcut inside a phrase has the names of the language's keyboards: `Strg+Umschalt+P` in German,
  `Ctrl+Mayús+P` in Spanish, `Ctrl+Maj+P` in French, `Ctrl+Shift+P` in Portuguese, Japanese and Chinese. The
  shortcuts the app adds by itself take the key names from the phrases of `chord_label` (`Shift`,
  `Delete`, context `the key`). On macOS both are turned into the system's symbols.
- A number inside a phrase has the language's marks: `30.000` in German, `30 000` in French. A format
  code between parentheses (`0.00%`, `#,0`) is code: it stays as it is.
- A phrase that counts agrees with its number in each form, verb and participle included.

## Check a file

`cargo xtask lang` (with [Rust](https://rustup.rs) installed) adds the phrases that are missing,
lists for each language what is translated, missing and unused, and checks the files. Without
Rust, the pull request's checks do it. A check fails on a file that does not read (a missing
comma, a quotation mark without its `\`), a parameter lost or invented, a plural form the language does
not have, or a control character. A missing translation never fails.

When a phrase leaves the code, its translation moves to the `unused` list at the end of the file: it
comes back by itself if the phrase does, and can be copied to the phrase that replaced it.
`cargo xtask lang --prune` drops the list.

## See it in the app

`cargo run -p bicraft-desktop -- --lang de`, or choose the language on the start screen or in File ›
Options and settings › Options › Global › Regional settings. `--lang qps-ploc` shows a made-up
language, longer and accented, in brackets: a text without brackets is in no catalogue, and one
without its closing bracket is cut.

## Start a language

`cargo xtask lang --new nl Nederlands` writes `crates/ui/lang/nl.json` with every phrase and prints
the plural forms the language counts with. The tag is
[BCP 47](https://www.rfc-editor.org/info/bcp47): the language alone when one file serves every
country, a region (`pt-BR`) or a script (`zh-Hans`) when it does not. The app offers the language once its
file holds a translation. The letters of Japanese, Chinese, Korean and Thai come from a font of the system,
or of the server in the browser; without one the app speaks English ([gaps-done.md](../history/gaps-done.md), G258).
Arabic, Hebrew, Persian and Urdu can be translated now but are not offered yet: the app's
window is not laid out from right to left (G257).

## From automatic to reviewed

`state` is `automatic` when a machine wrote or completed the file. Options
then shows a link to the file under the language.

A file becomes `reviewed` when someone whose native language it is has read every phrase, in the app or
in the file: they set `state` to `reviewed`, `reviewed_by` to the name they want to be credited
with, and `reviewed_on` to the date. A name is written only by the person it names or with their
consent; "a native speaker" is enough. Phrases added later show in English until someone
translates them; a machine completing the file sets it back to `automatic`.

## In the code

The English and the French stay side by side where the phrase is used, so they cannot drift apart:

```rust
l.t("Open", "Ouvrir")
tr!(l, "Close {name}", "Fermer {name}", name)
trn!(l, rows, ["{n} row", "{n} rows"], ["{n} ligne", "{n} lignes"])
```

A phrase is whole: never glue two pieces, since another language orders them differently. That
goes for a number or a name beside a word too: `"{n} rows"`, not `n` then `"rows"`.

When a box or a list stands inside the sentence, the phrase stays whole with a parameter for each,
and `around!` cuts it there. Draw every text it gives, even one the English leaves empty
(`widgets::words` draws nothing for an empty one):

```rust
let ([from, to], end) = around!(l, "{low} to {high}", "{low} à {high}", low, high);
```

When the same English has two meanings and the French tells them apart, there is nothing to do. When
the French is the same too, one of the two says its meaning after `##`, which is never shown:

```rust
l.t("Square", "Carré")              // the shape
l.t("Square", "Carré##power of 2")  // the number
```

`cargo xtask lang` collects the phrases by reading the source, and fails on a French text that is in
no phrase. Run it after changing a phrase and commit the files with the change; other languages' missing
translations do not hold it back.
