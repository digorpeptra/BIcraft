//! Fuzz smoke test: mutated TypeScript sources of a custom visual must give a script or an
//! error, never a hang, a stack overflow or a panic that leaves `bundle`. Mirrors the
//! `visual_sources` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use std::collections::BTreeMap;

/// Documents are the project's sources, the first one the entry (shared logic with the fuzz
/// target).
fn exercise(data: &[u8]) {
    let files: BTreeMap<String, String> = smoke::docs(data)
        .into_iter()
        .map(|(n, d)| (n, String::from_utf8_lossy(&d).into_owned()))
        .collect();
    if let Some(entry) = files.keys().next().cloned() {
        let _ = bicraft_tsbuild::bundle(&files, &entry);
        let options = bicraft_tsbuild::Options {
            externals: files.clone().into_iter().collect(),
            minify: true,
            source_map: true,
            ..Default::default()
        };
        let _ = bicraft_tsbuild::bundle_with(&files, &entry, &options);
        let one = BTreeMap::from([("a.js".to_string(), String::new())]);
        let _ = bicraft_tsbuild::bundle_with(&one, "a.js", &options);
        for text in files.values() {
            let small = bicraft_tsbuild::minify_css(text);
            assert_eq!(bicraft_tsbuild::minify_css(&small), small, "{text}");
        }
    }
}

#[test]
fn visual_sources() {
    let project = |docs: &[(&str, &str)]| {
        let docs: Vec<(String, Vec<u8>)> = docs
            .iter()
            .map(|(n, t)| ((*n).to_string(), t.as_bytes().to_vec()))
            .collect();
        smoke::pack_docs(&docs)
    };
    let seeds = vec![
        project(&[
            (
                "src/a.ts",
                "import { add } from './b';\nexport class V { private n: number = add(1, 2); get v(): string { return `${this.n}`; } }\nenum E { A, B = 4 }\n",
            ),
            (
                "src/b.ts",
                "export const add = (a: number, b: number): number => a + b;\nexport type T<K extends keyof V> = K extends 'a' ? V[K] : never;\ninterface V { a: string }\n",
            ),
        ]),
        project(&[(
            "a.ts",
            "async function* f<T>(x?: T[]) { for await (const y of x ?? []) yield y!; }\nlabel: for (;;) { if (1) break label; else continue; }\nlet { a, ...r } = { a: 1, b: /re/g } as any;\n",
        )]),
        project(&[(
            "a.js",
            "export default (function () { try { throw new Error('x') } catch { return 2 ** 3 } finally { } })();\n",
        )]),
    ];
    for s in &seeds {
        let files: BTreeMap<String, String> = smoke::docs(s)
            .into_iter()
            .map(|(n, d)| (n, String::from_utf8(d).unwrap()))
            .collect();
        let entry = files.keys().next().unwrap().clone();
        bicraft_tsbuild::bundle(&files, &entry).unwrap();
    }
    let dict: &[&[u8]] = &[
        b"(",
        b")",
        b"{",
        b"}",
        b"[",
        b"]",
        b"=>",
        b"!",
        b"?",
        b":",
        b"`${",
        b"import './b';",
        b"export ",
        b"<",
        b">",
        b"extends ",
        b"class ",
        b"async ",
        b"await ",
        b"yield ",
        b"new ",
        b"enum ",
        b"namespace N {",
        b"@dec ",
        b"//",
        b"/*",
        b"\"",
        b"'",
    ];
    smoke::run("visual_sources", &seeds, dict, 1500, exercise);
}
