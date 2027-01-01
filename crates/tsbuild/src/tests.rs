use std::collections::BTreeMap;

use super::*;

fn files(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
}

const VISUAL: &str = r#"
import powerbi from "powerbi-visuals-api";
import VisualConstructorOptions = powerbi.extensibility.visual.VisualConstructorOptions;
import { label } from "./util";

interface Point { x: number; y: number }

export class Visual {
    private target: HTMLElement;
    private count: number = 0;
    constructor(options: VisualConstructorOptions) {
        this.target = options.element;
    }
    public update(p: Point): string {
        this.count += 1;
        return label(p.x as number) + this.count;
    }
}
"#;

#[test]
fn strips_types_and_bundles_relative_imports_into_one_script() {
    let src = files(&[
        ("src/visual.ts", VISUAL),
        (
            "src/util.ts",
            "export function label(n: number): string { return `n=${n}`; }",
        ),
        (
            "plugin.js",
            "import { Visual } from \"./src/visual\";\nwindow.made = new Visual({element: null});",
        ),
    ]);
    let out = bundle(&src, "plugin.js").unwrap();
    let js = &out.js;
    assert!(js.contains("class Visual"), "{js}");
    assert!(js.contains("function label"), "{js}");
    assert!(js.contains("window.made"), "{js}");
    // no types, no module syntax, no import of the API package
    for gone in [
        "interface",
        ": number",
        "import ",
        "export ",
        "powerbi-visuals-api",
        "as number",
    ] {
        assert!(!js.contains(gone), "`{gone}` left in:\n{js}");
    }
    assert_eq!(out.modules, ["plugin.js", "src/util.ts", "src/visual.ts"]);
}

#[test]
fn errors_name_the_file_and_line() {
    let src = files(&[("src/visual.ts", "let a: number = 1;\nlet b = ;\n")]);
    let e = bundle(&src, "src/visual.ts").unwrap_err();
    assert!(e.starts_with("src/visual.ts:2:"), "{e}");
}

#[test]
fn packages_missing_files_and_bad_paths_are_refused() {
    let e = bundle(
        &files(&[("a.ts", "import * as d3 from \"d3\";\nconsole.log(d3);")]),
        "a.ts",
    )
    .unwrap_err();
    assert!(e.contains("`d3`, a package"), "{e}");
    let e = bundle(
        &files(&[("a.ts", "import { x } from \"./nope\";\nconsole.log(x);")]),
        "a.ts",
    )
    .unwrap_err();
    assert!(e.contains("`./nope`"), "{e}");
    // an import cannot climb out of the project
    let e = bundle(
        &files(&[("a.ts", "import { x } from \"../../etc/x\";\nconsole.log(x);")]),
        "a.ts",
    )
    .unwrap_err();
    assert!(e.contains("../../etc/x"), "{e}");
    assert!(bundle(&files(&[("../a.ts", "")]), "../a.ts").is_err());
    assert!(bundle(&files(&[("a.ts", "")]), "b.ts").is_err());
    let big = "x".repeat(MAX_FILE_BYTES + 1);
    assert!(bundle(&files(&[("a.ts", big.as_str())]), "a.ts").is_err());
}

#[test]
fn hostile_sources_give_errors_not_panics() {
    for text in [
        "",
        "export {}",
        "(((((((((((",
        "class { }",
        "import x from './a.ts'; export default x;",
        "\u{feff}let x = 1;",
        "enum E { A, B } console.log(E.A);",
        "namespace N { export const a = 1; } console.log(N.a);",
        "@dec class C {}",
        "import './a';\nconsole.log(1);",
        "export * from './a';",
        "const x = import('./b'); export default x;",
        "let a = <any>1;",
        "declare module 'x' { }",
    ] {
        let _ = bundle(&files(&[("a.ts", text)]), "a.ts");
    }
    // import cycles (the bundler would recurse without end) are refused, named
    let e = bundle(
        &files(&[("a.ts", "import x from './a.ts'; export default x;")]),
        "a.ts",
    )
    .unwrap_err();
    assert!(e.contains("import cycle a.ts → a.ts"), "{e}");
    let e = bundle(
        &files(&[
            ("a.ts", "import { b } from './b';\nexport const a = b;"),
            (
                "b.ts",
                "import { a } from './a';\nexport const b = 1; console.log(a);",
            ),
        ]),
        "a.ts",
    )
    .unwrap_err();
    assert!(e.contains("a.ts → b.ts → a.ts"), "{e}");
    // a module imported twice (a diamond) is no cycle
    let out = bundle(
        &files(&[
            (
                "a.ts",
                "import { b } from './b';\nimport { c } from './c';\nconsole.log(b, c);",
            ),
            ("b.ts", "import { d } from './d';\nexport const b = d + 1;"),
            ("c.ts", "import { d } from './d';\nexport const c = d + 2;"),
            ("d.ts", "export const d: number = 1;"),
        ]),
        "a.ts",
    );
    assert!(out.is_ok(), "{out:?}");
    // deep nesting is refused before the parser recurses; what passes the cap compiles
    let deep = format!("let x = {}1{};", "(".repeat(5000), ")".repeat(5000));
    let e = bundle(&files(&[("a.ts", deep.as_str())]), "a.ts").unwrap_err();
    assert!(e.contains("nested deeper"), "{e}");
    let ok = format!(
        "let x = {}1{};\nconsole.log(x);",
        "(".repeat(MAX_NESTING),
        ")".repeat(MAX_NESTING)
    );
    assert!(bundle(&files(&[("a.ts", ok.as_str())]), "a.ts").is_ok());
}

/// Sources that nest without brackets, or whose strings hide the brackets' count, are refused
/// before swc calls itself for each level (each of these overflowed its stack, or ran for
/// minutes); the same forms at an ordinary depth compile.
#[test]
fn nesting_without_brackets_is_refused() {
    let forms: [(&str, &str, &str); 13] = [
        ("let x = ", "(\")\" + ", "1"),
        ("let x = ", "a => ", "1"),
        ("let x = ", "!", "1"),
        ("let x = ", "a ? b : ", "1"),
        ("let x = ", "1 + ", "1"),
        ("let x = ", "new ", "a"),
        ("let a; ", "if (a)\n", "a;"),
        ("let a; ", "if (a) a; else ", "a;"),
        ("let a: ", "A<", "b"),
        ("let a: ", "keyof\n", "b"),
        ("", "l: ", ";"),
        // a regular expression whose quote would hide what follows
        ("let a; ", "if (a) /`/; (", "`)`"),
        ("let a; ", "(a) / `)` + (", "1"),
    ];
    for (head, repeated, tail) in forms {
        let source = |n: usize| {
            let closed = match repeated {
                "(\")\" + " | "(a) / `)` + (" => ")".repeat(n),
                "A<" => ">".repeat(n),
                _ => String::new(),
            };
            format!("{head}{}{tail}{closed}", repeated.repeat(n))
        };
        let e = bundle(&files(&[("a.ts", &source(100_000))]), "a.ts").unwrap_err();
        assert!(e.contains("nested") || e.contains("divide"), "{repeated}: {e}");
        if !repeated.contains('`') {
            // a label may not be nested in itself
            let n = if repeated == "l: " { 1 } else { 20 };
            let ok = bundle(&files(&[("a.ts", &source(n))]), "a.ts");
            assert!(ok.is_ok(), "{repeated}: {ok:?}");
        }
    }
}

/// Long but flat sources are not mistaken for deep ones, with or without semicolons.
#[test]
fn long_flat_sources_compile() {
    let functions = |n: usize| -> String {
        (0..n)
            .map(|i| {
                format!(
                    "function f{i}(a: number, b?: Array<string>) {{\n  let n = a++ / 2, x = b![0] / n\n  if (!!x && !/[(]/.test(`${{x}}`)) return n! / 2\n  if (x < {i} && /[/\"]/.test(`${{x}}`)) return x\n  for (const y of b ?? []) x > 1\n}}\n"
                )
            })
            .collect()
    };
    let class: String = (0..3000)
        .map(|i| format!("  private p{i}: number = {i}\n  get q{i}(): number {{ return this.p{i} / 2 }}\n"))
        .collect();
    let minified: String = (0..3000)
        .map(|i| format!("function g{i}(a){{return a<{i}}}"))
        .collect();
    let table: String = (0..5000).map(|i| format!("[{i}, 'a)', \"b(\"],\n")).collect();
    let ts = format!(
        "{}export class C {{\n{class}}}\nexport const t = [{table}];\n",
        functions(500)
    );
    assert_eq!(crate::nesting::check(&ts), Ok(()));
    assert_eq!(crate::nesting::check(&minified), Ok(()));
    let small = functions(5);
    let out = bundle(&files(&[("a.ts", small.as_str())]), "a.ts");
    assert!(out.is_ok(), "{out:?}");
}

fn options(minify: bool, source_map: bool) -> Options {
    Options {
        global: Some("visual1".into()),
        externals: Vec::new(),
        minify,
        source_map,
    }
}

/// The 1-based line and column of `needle` in `text`, columns in UTF-16 code units.
fn place(text: &str, needle: &str) -> (usize, usize) {
    let at = text
        .find(needle)
        .unwrap_or_else(|| panic!("`{needle}` not in:\n{text}"));
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, before[start..].encode_utf16().count() + 1)
}

/// The source, line and column (1-based) that `map` gives a place of the script: the last segment
/// at or before it on its line.
fn origin(map: &str, line: usize, col: usize) -> Option<(String, usize, usize)> {
    let map: serde_json::Value = serde_json::from_str(map).unwrap();
    assert_eq!(map["version"], 3);
    let digits = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let numbers = |segment: &str| {
        let (mut out, mut n, mut shift) = (Vec::new(), 0i64, 0);
        for c in segment.chars() {
            let d = digits.find(c).unwrap() as i64;
            n |= (d & 31) << shift;
            shift += 5;
            if d & 32 == 0 {
                out.push(if n & 1 == 1 { -(n >> 1) } else { n >> 1 });
                (n, shift) = (0, 0);
            }
        }
        out
    };
    let mut at = [0i64; 3];
    let mut best = None;
    for (i, l) in map["mappings"].as_str().unwrap().split(';').enumerate() {
        let mut to = 0;
        for segment in l.split(',').filter(|s| !s.is_empty()) {
            let n = numbers(segment);
            assert_eq!(n.len(), 4, "{segment}");
            to += n[0];
            assert!(to >= 0);
            for k in 0..3 {
                at[k] += n[k + 1];
                assert!(at[k] >= 0, "{at:?}");
            }
            if i + 1 == line && (to as usize) < col {
                best = Some(at);
            }
        }
    }
    best.map(|b| {
        let name = map["sources"][b[0] as usize].as_str().unwrap().to_string();
        (name, b[1] as usize + 1, b[2] as usize + 1)
    })
}

/// Every refusal names the file, the line and the column it is about.
#[test]
fn what_is_refused_is_named_by_its_file_and_line() {
    let refused = |list: &[(&str, &str)], place: &str, why: &str| {
        let e = bundle(&files(list), list[0].0).unwrap_err();
        assert!(e.starts_with(place), "{place}: {e}");
        assert!(e.contains(why), "{why}: {e}");
    };
    refused(
        &[("src/a.ts", "\n\nimport * as d3 from \"d3\";\nconsole.log(d3);")],
        "src/a.ts:3:1: ",
        "`d3`, a package",
    );
    refused(
        &[(
            "src/a.ts",
            "let x = 1;\nexport { y } from \"./nope\";\nconsole.log(x);",
        )],
        "src/a.ts:2:1: ",
        "`./nope`, which is not a .ts or .js file",
    );
    refused(&[("a.ts", "\nimport \"./view.tsx\";")], "a.ts:2:1: ", "JSX");
    refused(
        &[
            ("src/a.ts", "import { v } from \"./view\";\nv();"),
            ("src/view.tsx", ""),
        ],
        "src/a.ts:1:1: ",
        "JSX",
    );
    refused(
        &[("a.ts", "import \"../style/visual.less\";")],
        "a.ts:1:1: ",
        "pbiviz.json `style`",
    );
    refused(
        &[
            ("a.ts", "import { b } from './b';\nexport const a = b;"),
            (
                "b.ts",
                "export const b = 1;\nimport { a } from './a'; console.log(a);",
            ),
        ],
        "b.ts:2:1: ",
        "import cycle a.ts → b.ts → a.ts",
    );
    refused(
        &[("a.ts", "export function f() {\n    return import(\"./b\");\n}")],
        "a.ts:2:12: ",
        "`import(\"./b\")`",
    );
    refused(
        &[("a.ts", "import d3 = require(\"d3\");\nconsole.log(d3);")],
        "a.ts:1:",
        "`require(\"d3\")`",
    );
    refused(
        &[(
            "a.js",
            "var x = 1;\nvar d3 = require(\"d3\"), y = 2;\nconsole.log(x, d3, y);",
        )],
        "a.js:2:",
        "`require(\"d3\")`",
    );
    // what a web page can do stays: an address, a computed one, a test for Node inside a function
    let ok = "export const f = (u: string) => [import(\"https://example.com/x.js\"), import(u)];\n\
              (function (r: any) { if (typeof r === 'object') { require('fs'); } })(null);";
    assert!(bundle(&files(&[("a.ts", ok)]), "a.ts").is_ok());
    // a type-only `import … = require` goes with the types
    let types = "import powerbi = require(\"powerbi-visuals-api\");\n\
                 export function f(v: powerbi.DataView) { return v; }";
    assert!(bundle(&files(&[("a.ts", types)]), "a.ts").is_ok());
}

/// `externalJS`: the scripts stand before the bundle in the order given, each read as a page's
/// own script is.
#[test]
fn plain_scripts_stand_before_the_bundle_in_order() {
    let src = files(&[("a.ts", "declare const first: any;\nconsole.log(first.name);")]);
    let run = |externals: &[(&str, &str)], minify: bool| {
        let externals = externals
            .iter()
            .map(|(n, t)| (n.to_string(), t.to_string()))
            .collect();
        bundle_with(
            &src,
            "a.ts",
            &Options {
                externals,
                ..options(minify, false)
            },
        )
    };
    let one = "\"use strict\";\nvar first = (function () { return { name: 1 }; })()";
    let two = "(function (longParameter) { longParameter.second = first; })(this) // the end\n//# sourceMappingURL=two.js.map";
    for minify in [false, true] {
        let js = run(&[("lib/one.js", one), ("lib/two.js", two)], minify)
            .unwrap()
            .js;
        let at = |s: &str| js.find(s).unwrap_or_else(|| panic!("`{s}` not in:\n{js}"));
        assert!(
            at("var first") < at(".second") && at(".second") < at("var visual1"),
            "{js}"
        );
        // a directive of the first script does not hold for the others, no call runs into the
        // next script, and a map of one script is not taken for the whole
        assert!(js.starts_with(';'), "{js}");
        let between = &js[at(".second")..at("var visual1")];
        assert!(between.trim_end().ends_with(';'), "{js}");
        assert!(!js.contains("two.js.map"), "{js}");
    }
    let refused = |text: &str, place: &str, why: &str| {
        let e = run(&[("lib/x.js", text)], false).unwrap_err();
        assert!(e.starts_with(place) && e.contains(why), "{place} {why}: {e}");
    };
    refused(
        "var a = 1;\nexport default a;",
        "lib/x.js:2:1: ",
        "`externalJS` takes plain scripts",
    );
    refused("var a = 1;\nvar b = ;", "lib/x.js:2:", "");
    refused("\n\nmodule.exports = {};", "lib/x.js:3:1: ", "CommonJS");
    refused("exports.a = 1;", "lib/x.js:1:1: ", "`exports.a`");
    refused("const d3 = require('d3');", "lib/x.js:1:", "CommonJS");
    let umd = "(function (root, make) { if (typeof exports === 'object') { module.exports = make(); } \
               else { root.lib = make(); } })(this, function () { return 1; });";
    assert!(run(&[("lib/x.js", umd)], true).is_ok());
    let deep = format!("var x = {}1{};", "(".repeat(5000), ")".repeat(5000));
    assert!(run(&[("lib/x.js", &deep)], false).unwrap_err().contains("nested"));
    assert!(run(&[("../x.js", "1")], false).is_err());
}

/// What the project's own files state of a licence stays above the script, small or not, each once; the
/// source map still points at the right lines.
#[test]
fn a_licence_in_a_source_file_is_kept() {
    let src = files(&[
        (
            "a.ts",
            "/*! Visual 2.0 | MIT */\n// plain\nimport { twice } from \"./b\";\nexport const made: number = twice(4);\n",
        ),
        (
            "b.ts",
            "/*! Visual 2.0 | MIT */\n// Copyright 2026 B\nexport function twice(n: number) { return n * 2; }\n",
        ),
    ]);
    for small in [false, true] {
        let out = bundle_with(&src, "a.ts", &options(small, true)).unwrap();
        let head: Vec<&str> = out.js.lines().take(2).collect();
        assert_eq!(
            head,
            ["/*! Visual 2.0 | MIT */", "// Copyright 2026 B"],
            "{}",
            out.js
        );
        assert!(!out.js.contains("plain"), "{}", out.js);
        let bare = bundle_with(
            &src.iter()
                .map(|(k, v)| (k.clone(), v.replace("/*!", "/* ").replace("Copyright", "Written")))
                .collect(),
            "a.ts",
            &options(small, true),
        )
        .unwrap();
        // two lines lower, and the same places
        let mappings = |o: &Output| {
            let map: serde_json::Value = serde_json::from_str(o.source_map.as_ref().unwrap()).unwrap();
            map["mappings"].as_str().unwrap().to_string()
        };
        assert_eq!(mappings(&out), format!(";;{}", mappings(&bare)));
    }
}

/// The minified script is smaller, keeps every name something else may use, and no licence is
/// lost.
#[test]
fn minifying_shortens_local_names_only() {
    let src = files(&[(
        "a.ts",
        r#"
// a comment
export class Visual {
    public update(incomingOptions: { shownValue: number }): number {
        const doubledValue = incomingOptions.shownValue * 2;
        const { shownValue } = incomingOptions;
        return Math.max(doubledValue, shownValue) + hostGlobal.offset;
    }
}
declare const hostGlobal: { offset: number };
(window as any).made = Visual;
"#,
    )]);
    let plain = bundle_with(&src, "a.ts", &options(false, false)).unwrap().js;
    let small = bundle_with(&src, "a.ts", &options(true, false)).unwrap().js;
    assert!(plain.starts_with("var visual1 = "), "{plain}");
    assert!(small.starts_with("var visual1="), "{small}");
    assert!(small.len() < plain.len(), "{small}");
    for gone in ["incomingOptions", "doubledValue", "  "] {
        assert!(plain.contains(gone), "{plain}");
        assert!(!small.contains(gone), "`{gone}` left in {small}");
    }
    for kept in [
        "update(",
        ".shownValue",
        "shownValue:",
        "hostGlobal.offset",
        "Math.max",
        ".made",
    ] {
        assert!(small.contains(kept), "`{kept}` gone from {small}");
    }
    let external = |text: &str| {
        let o = Options {
            externals: vec![("lib/x.js".into(), text.into())],
            ..options(true, false)
        };
        bundle_with(&src, "a.ts", &o).unwrap().js
    };
    // the licence of a library stays, its other comments go; its global names stay
    let js = external(
        "/*! Lib 1.0 | MIT */\n/* plain */ var sharedName = 1; // @license own\nfunction sharedMaker(longName) { return longName; }\n// Copyright 2026 A\n",
    );
    assert!(
        js.contains("/*! Lib 1.0 | MIT */") && js.contains("// @license own\n"),
        "{js}"
    );
    assert!(js.contains("// Copyright 2026 A\n"), "{js}");
    assert!(!js.contains("plain") && !js.contains("longName"), "{js}");
    assert!(
        js.contains("var sharedName=") && js.contains("function sharedMaker("),
        "{js}"
    );
    // a script that is small already is kept as it is
    let js = external("var q=1");
    assert!(js.contains("var q=1\n;\n"), "{js}");
    // names a direct eval or a `with` can read stay
    let js = external(
        "function f(seenByEval) { return eval('seenByEval'); }\n\
         function g(seenByWith, o) { with (o) { return seenByWith; } }\n\
         function h(notSeen) { return notSeen; }",
    );
    assert!(
        js.contains("f(seenByEval)") && js.contains("g(seenByWith,"),
        "{js}"
    );
    assert!(!js.contains("notSeen"), "{js}");
}

/// More local names than there are letters: no two of a scope become one, none is a word of the
/// language or a name the script takes from outside.
#[test]
fn short_names_are_distinct_and_free() {
    let n = 4000;
    let mut text = String::from("export function f(): number {\n");
    for i in 0..n {
        text.push_str(&format!("    let local{i} = a + do1 + {i};\n"));
    }
    text.push_str("    return 0");
    for i in 0..n {
        text.push_str(&format!(" + local{i}"));
        if i % 100 == 99 {
            text.push_str("; f(); 0");
        }
    }
    text.push_str(";\n}\ndeclare const a: number, do1: number;\n");
    let js = bundle_with(&files(&[("a.ts", &text)]), "a.ts", &options(true, false))
        .unwrap()
        .js;
    let names: Vec<&str> = js
        .split("let ")
        .skip(1)
        .flat_map(|d| d.split(';').next().unwrap().split(','))
        .filter_map(|d| d.split_once("=a+do1+").map(|(name, _)| name))
        .collect();
    assert_eq!(names.len(), n, "{}", &js[..400]);
    let distinct: std::collections::BTreeSet<&&str> = names.iter().collect();
    assert_eq!(distinct.len(), n);
    for taken in ["a", "do1", "do", "if", "in", "let", "new"] {
        assert!(!names.contains(&taken), "{taken}");
    }
}

/// Each piece of the script leads back to its line and column in the project's own file, through
/// the TypeScript strip, the bundling, the minification and the scripts put before.
#[test]
fn the_source_map_leads_back_to_the_project_files() {
    let util = "// é😀 a first line\nexport enum Kind { One, Two }\n\nexport function label(n: number): string {\n    /* 😀 */ const s: string = \"é😀\"; return s + `util-text ${n}`;\n}\n";
    let main = "import { label, Kind } from \"./util\";\ninterface P { x: number }\n\nexport class V {\n    private p: P = { x: 1 };\n    show(): string {\n        const labelled: string = label(this.p.x as number); throwAway(\"main-text\");\n        return labelled + Kind.Two;\n    }\n}\ndeclare function throwAway(s: string): void;\nnew V().show();\n";
    let old = "/*! a licence */\r\nvar libValue = 1;\r\n\r\nvar other = 'lib-text';\n";
    let src = files(&[
        ("src/main.ts", main),
        ("src/util.ts", util),
        ("src/unused.ts", "let x = ;"),
    ]);
    for minify in [false, true] {
        let o = Options {
            externals: vec![("lib/old.js".into(), old.into())],
            ..options(minify, true)
        };
        let out = bundle_with(&src, "src/main.ts", &o).unwrap();
        let map = out.source_map.unwrap();
        let from = |needle: &str| {
            let (line, col) = place(&out.js, needle);
            origin(&map, line, col).unwrap_or_else(|| panic!("no origin of `{needle}`"))
        };
        for (needle, file, text, exact) in [
            ("\"main-text\"", "src/main.ts", main, true),
            ("throwAway", "src/main.ts", main, true),
            ("util-text", "src/util.ts", util, false),
            ("\"é😀\"", "src/util.ts", util, true),
            ("lib-text", "lib/old.js", old, false),
        ] {
            let (name, line, col) = from(needle);
            let want = place(text, needle);
            assert_eq!((name.as_str(), line), (file, want.0), "minify {minify}: {needle}");
            if exact {
                assert_eq!(col, want.1, "minify {minify}: {needle}");
            }
        }
        // the sources travel with the map
        let json: serde_json::Value = serde_json::from_str(&map).unwrap();
        let names = json["sources"].as_array().unwrap();
        let i = names.iter().position(|n| n == "src/util.ts").unwrap();
        assert_eq!(json["sourcesContent"][i], util);
        assert!(!names.iter().any(|n| n == "src/unused.ts"));
        // asking for the map changes nothing of the script
        let same = Options {
            source_map: false,
            ..o
        };
        let without = bundle_with(&src, "src/main.ts", &same).unwrap();
        assert_eq!(without.js, out.js);
        assert_eq!(without.source_map, None);
    }
}

#[test]
fn a_smaller_style_sheet_reads_the_same() {
    for (css, want) in [
        (
            "/* a title */\n.a > .b,\n.c  {\n    color : red;\n    margin: 0  4px;\n}\n\n.d { }\n",
            ".a > .b, .c{color : red;margin: 0 4px;}.d{}",
        ),
        // a comment that states a licence, one between two tokens, one alone
        ("/*! MIT */ a{}", "/*! MIT */ a{}"),
        ("a/* x */.b/* y */ .c{}", "a/**/.b .c{}"),
        ("a{/* x */}", "a{}"),
        // strings, addresses and escapes are copied
        (
            "a::before{content:\"/*  no */ \\\"  ;\" ;b:'  '}",
            "a::before{content:\"/*  no */ \\\"  ;\";b:'  '}",
        ),
        ("a{b:URL( http://x/*y  ) c}", "a{b:URL( http://x/*y  ) c}"),
        ("a{b:url( \"x  y\" )}", "a{b:url( \"x  y\" )}"),
        (".a\\;  .b{}", ".a\\; .b{}"),
        ("a{width:calc(1px  +  2px)}", "a{width:calc(1px + 2px)}"),
        ("", ""),
        ("/* open", ""),
        ("a{b:'open", "a{b:'open"),
        ("é\\", "é\\"),
    ] {
        assert_eq!(minify_css(css), want, "{css}");
        assert_eq!(minify_css(want), want, "again: {want}");
    }
}
