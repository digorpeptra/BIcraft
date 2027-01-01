# The Inspiration report: how it is written

The report itself, page by page, is in [Inspiration](../inspiration.md).

## Change it

The report is written from one file, [`examples/inspiration.json`](../../examples/inspiration.json), which says each page and each variant once, with its texts in both languages. After a change:

```sh
cargo xtask templates inspiration   # the report, in English and French
cargo xtask templates thumbs
cargo xtask templates gallery       # the pictures of this page
cargo xtask templates visuals       # those of visuals.md
```

A page needs a name, a sentence that says when to use the visual, the questions it answers and three to five variants of clearly different characters. It is a composition:

- `cells` gives the place of each variant, `[x, y, width, height]` on a grid of twelve by twelve: one large, the others around it, no empty half. `width` makes a page narrower than 1280, so that a visual whose words have a fixed size shows them larger.
- `side` puts the page's name in a column on the left, on `lines` lines, instead of over the variants; `head` is its size.
- `look` names what the page and each variant stand on, from the list `looks`: a ground, inks, a title's font and size, corners. One page has one look, unless showing several is its subject (Histogram, Spec). `with` changes one of its colours or sizes.
- `identity`, in a look, is the [visual identity](../formats/visual-identity.md) its BIcraft visuals are drawn in: a ready one (`press`, `poster`, `soft`, `comic`, `night`) or one of the list `identities`, whose settings are those of an identity's file.
  `settings` changes some of them for one variant, for instance `{"accent": {"on": "none"}}`. Each is an ordinary setting: a variant copied into another report keeps it, and the Format pane shows it.
- A variant's `title` is what its data shows, a conclusion; `sub`, the small line under it, says when to use the visual. `so` is the title as a condition of the model
  (`CALCULATE([This year], Shop[Shop] = "Lyon") > …`): a test holds it true, so a change of the data cannot leave a wrong title. `phone_title` is a shorter one for a phone.
- `pictures` says which variants are together on the cover of [visuals.md](../visuals.md), and a page's `file`, `strip` and `abreast` the name of its pictures there, the height of its strip, and how many of its other faces stand in a row.
- `dress` gives Power BI's own visuals what their look asks of them, and the sizes they take on a phone. `$ink` in a command or in a setting is the look's `ink`.
- Power BI's own visuals have no patterns, outlines nor bar ends: their pages take the colours, the fonts and the ground of the look, and Columns, Bars, Areas and Pie and donut begin with the same chart by BIcraft, in the whole identity.
- The fonts are lists that end with one Linux has: Georgia, Trebuchet MS, Arial Black, Consolas, Courier New, Rockwell. The pictures of this page are drawn with the fonts of a Linux machine; Georgia is the bundled Gelasio there, of the same widths.

Tests keep it true. `crates/engine/tests/report/inspiration_tests.rs`: every variant draws and its settings change what is
drawn, in both languages; the contents lead to every page, and each of BIcraft's visuals and of the ready identities has one; the first and the last variant of each page, taken into another report with that report's fields, draw there and are the same once saved and opened again.
Each title that has a condition is true, and no text is under 11 px on a page 1280 wide.
`templates_checks_tests.rs`: every text is whole and has 4.5:1 of contrast on its ground. `xtask/src/inspiration.rs`: the variants of a page stay in it and never meet.
