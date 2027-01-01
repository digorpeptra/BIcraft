//! Text that runs from right to left, put back in the order it is read in: a page draws Arabic and Hebrew letters by
//! their place on the paper, so the glyphs of a line, left to right, give their words reversed. This undoes what the
//! Unicode Bidirectional Algorithm (UAX #9) does to show a line: numbers and Latin words inside keep their order, joined
//! forms are plain letters again (`docs/formats/pdf.md`).
//!
//! Role: sort pdf text

/// What a piece of text is to the order of a line (UAX #9, *Bidirectional Character Types*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// A letter of Latin, Greek, …: left to right.
    Left,
    /// A letter of Hebrew.
    Hebrew,
    /// A letter of Arabic or Syriac, after which digits are those of Arabic numbers.
    Arabic,
    Digit,
    /// What stays between two digits in every number: `,`, `.`, `:`, `/`.
    Within,
    /// A sign that stays between two digits but those after an Arabic letter.
    Sign,
    /// What belongs to the number beside it but after an Arabic letter: `%`, `€`.
    Unit,
    /// A mark drawn over the letter before it.
    Mark,
    Other,
}

fn class_of(c: char) -> Class {
    match c {
        '0'..='9' | '\u{660}'..='\u{669}' | '\u{6F0}'..='\u{6F9}' | '\u{66B}' | '\u{66C}' => Class::Digit,
        ',' | '.' | ':' | '/' | '\u{60C}' | '\u{A0}' => Class::Within,
        '+' | '-' | '\u{2212}' => Class::Sign,
        '%' | '#' | '$' | '\u{A2}'..='\u{A5}' | '°' | '±' | '‰' | '\u{66A}' | '\u{20A0}'..='\u{20CF}' => {
            Class::Unit
        }
        '\u{591}'..='\u{5BD}' | '\u{5BF}' | '\u{5C1}' | '\u{5C2}' | '\u{5C4}' | '\u{5C5}' | '\u{5C7}' => {
            Class::Mark
        }
        '\u{610}'..='\u{61A}' | '\u{64B}'..='\u{65F}' | '\u{670}' | '\u{6D6}'..='\u{6DC}' => Class::Mark,
        '\u{6DF}'..='\u{6E4}' | '\u{6E7}' | '\u{6E8}' | '\u{6EA}'..='\u{6ED}' => Class::Mark,
        '\u{FB1E}' | '\u{FE70}'..='\u{FE7F}' | '\u{300}'..='\u{36F}' => Class::Mark,
        '\u{FB29}' => Class::Sign,
        '\u{5BE}'..='\u{5FF}' | '\u{7C0}'..='\u{85F}' | '\u{FB1D}'..='\u{FB4F}' => Class::Hebrew,
        '\u{608}' | '\u{60B}' | '\u{60D}' | '\u{61B}'..='\u{7BF}' | '\u{860}'..='\u{8FF}' => Class::Arabic,
        '\u{FB50}'..='\u{FDFF}' | '\u{FE80}'..='\u{FEFC}' => Class::Arabic,
        c if c.is_alphanumeric() => Class::Left,
        _ => Class::Other,
    }
}

/// The class of a glyph's text: its first letter's or digit's, else its first character's.
fn class(piece: &str) -> Class {
    let strong = |c: &Class| !matches!(c, Class::Mark | Class::Other);
    let all = || piece.chars().map(class_of);
    all()
        .find(strong)
        .or_else(|| all().next())
        .unwrap_or(Class::Other)
}

/// Whether `text` has a letter that runs from right to left.
pub(crate) fn runs_left(text: &str) -> bool {
    // (every such letter is past U+0590, so two bytes or more from 0xD6 on)
    text.bytes().any(|b| b >= 0xD6)
        && text
            .chars()
            .any(|c| matches!(class_of(c), Class::Hebrew | Class::Arabic))
}

/// How many letters of `text` run from right to left, less those that run from left to right.
pub(crate) fn leaning(text: &str) -> i64 {
    text.chars().fold(0, |n, c| match class_of(c) {
        Class::Hebrew | Class::Arabic => n + 1,
        Class::Left => n - 1,
        _ => n,
    })
}

/// The text of `pieces`, what each glyph of a line shows from left to right, in the order it is read in; `from_right`:
/// the page is read from right to left, so a Latin word at the left of the line comes after the words at its right.
pub(crate) fn logical(pieces: &[&str], from_right: bool) -> String {
    let mut line: Vec<(&str, Class)> = pieces.iter().map(|p| (*p, class(p))).collect();
    if from_right {
        put_back(&mut line);
    } else {
        // each stretch from a right-to-left letter to the last before a left-to-right one
        let right = |c: Class| matches!(c, Class::Hebrew | Class::Arabic);
        let mut at = 0;
        while let Some(rest) = line.get_mut(at..) {
            let Some(start) = rest.iter().position(|p| right(p.1)) else {
                break;
            };
            let Some(run) = rest.get_mut(start..) else { break };
            let end = run.iter().position(|p| p.1 == Class::Left).unwrap_or(run.len());
            let Some(run) = run.get_mut(..end) else { break };
            let marks = |p: &&(&str, Class)| right(p.1) || p.1 == Class::Mark;
            let kept = run.iter().rposition(|p| marks(&p)).map_or(0, |i| i + 1);
            if let Some(run) = run.get_mut(..kept) {
                put_back(run);
            }
            at = at.saturating_add(start).saturating_add(end);
        }
    }
    let mut out = String::with_capacity(pieces.iter().map(|p| p.len()).sum());
    let inside: Vec<bool> = left_to_right(&line).collect();
    let turned = brackets_turned(&line, &inside);
    for ((piece, _), left) in line.iter().zip(&inside) {
        for c in piece.chars() {
            match (turned && !left).then(|| mirrored(c)).flatten() {
                Some(m) => out.push(m),
                None => push_plain(&mut out, c),
            }
        }
    }
    out
}

/// The cell `text` of a page read from right to left, without any letter, in the order it is read in: its numbers from
/// the right, each with its sign, drawn at the left end of it (`15.2-` is `-15.2`), before it. `None`: as it is.
pub(crate) fn numbers(text: &str) -> Option<String> {
    let letter = |c: char| matches!(class_of(c), Class::Left | Class::Hebrew | Class::Arabic);
    if text.contains(letter) || !text.contains(|c| class_of(c) == Class::Digit) {
        return None;
    }
    let signed = |word: &str| {
        let sign = word.chars().next_back().filter(|c| class_of(*c) == Class::Sign);
        let number = word.strip_suffix(sign?)?;
        let starts = number.chars().next().map(class_of);
        matches!(starts, Some(Class::Digit | Class::Unit)).then(|| format!("{}{number}", sign.unwrap_or('-')))
    };
    let words = text.split(' ').rev();
    let words: Vec<String> = words
        .map(|w| signed(w).unwrap_or_else(|| w.to_string()))
        .collect();
    Some(words.join(" "))
}

/// Whether each piece of a line in the order it is read in is of a stretch that runs from left to right.
fn left_to_right<'l>(line: &'l [(&str, Class)]) -> impl Iterator<Item = bool> + 'l {
    let mut ends = stretches(line).into_iter().peekable();
    (0..line.len()).map(move |i| {
        while ends.next_if(|(_, to)| *to <= i).is_some() {}
        ends.peek().is_some_and(|(from, _)| *from <= i)
    })
}

/// Reverses `line`, drawn from right to left, but for what runs from left to right inside it.
fn put_back(line: &mut [(&str, Class)]) {
    line.reverse();
    // a mark is drawn after its letter from the left, so before it now
    let mut i = 0;
    while let Some(rest) = line.get_mut(i..).filter(|r| !r.is_empty()) {
        let marks = rest.iter().take_while(|p| p.1 == Class::Mark).count();
        if let Some(cluster) = rest.get_mut(..=marks).filter(|_| marks > 0) {
            cluster.rotate_right(1);
        }
        i = i.saturating_add(marks).saturating_add(1);
    }
    for (from, to) in stretches(line) {
        if let Some(run) = line.get_mut(from..to) {
            run.reverse();
        }
    }
}

/// The stretches of `line`, in the order it is read in from right to left, that run from left to right: from one
/// left-to-right letter (or a number beside it) to the last before the next right-to-left one, and each number.
fn stretches(line: &[(&str, Class)]) -> Vec<(usize, usize)> {
    use Class::{Arabic, Digit, Hebrew, Left, Sign, Unit, Within};
    let at = |i: usize| line.get(i).map(|p| p.1);
    let mut out = Vec::new();
    let mut after_arabic = false;
    let mut i = 0;
    while let Some(class) = at(i) {
        match class {
            Arabic => after_arabic = true,
            Hebrew => after_arabic = false,
            _ => {}
        }
        let starts =
            matches!(class, Left | Digit) || (class == Unit && !after_arabic && at(i + 1) == Some(Digit));
        if !starts {
            i += 1;
            continue;
        }
        let run = line.get(i..).unwrap_or_default();
        let until = run.iter().position(|p| matches!(p.1, Hebrew | Arabic));
        let run = run.get(..until.unwrap_or(run.len())).unwrap_or_default();
        let end = if run.iter().any(|p| p.1 == Left) {
            let last = run.iter().rposition(|p| matches!(p.1, Left | Digit));
            after_arabic = false;
            i + last.map_or(1, |n| n + 1)
        } else {
            let mut end = i + 1;
            while let Some(c) = at(end) {
                let joins = match c {
                    Digit => true,
                    Within => at(end + 1) == Some(Digit) && at(end.saturating_sub(1)) == Some(Digit),
                    Sign => {
                        !after_arabic
                            && at(end + 1) == Some(Digit)
                            && at(end.saturating_sub(1)) == Some(Digit)
                    }
                    Unit => !after_arabic,
                    _ => false,
                };
                if !joins {
                    break;
                }
                end += 1;
            }
            end
        };
        out.push((i, end));
        i = end;
    }
    out
}

/// The bracket that `c` is drawn as from right to left.
fn mirrored(c: char) -> Option<char> {
    Some(match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => return None,
    })
}

/// Whether the brackets outside the stretches `inside` are as they are drawn, not as they are written: some programs give the
/// one, others the other, so the first that closes before any opens says it.
fn brackets_turned(line: &[(&str, Class)], inside: &[bool]) -> bool {
    let outside = line.iter().zip(inside).filter(|(_, left)| !**left);
    let mut brackets = outside
        .flat_map(|(p, _)| p.0.chars())
        .filter(|c| mirrored(*c).is_some());
    brackets
        .next()
        .is_some_and(|c| matches!(c, ')' | ']' | '}' | '>' | '»'))
}

/// The plain letters of Unicode's presentation forms (the compatibility mappings of the Unicode Character Database), one
/// word for each character from the first on; `_`: none.
const FORMS: [(char, &str); 4] = [
    (
        '\u{FB1D}',
        "יִ _ ײַ ע א ד ה כ ל ם ר ת + שׁ שׂ שּׁ שּׂ אַ אָ אּ בּ גּ דּ הּ וּ זּ _ טּ יּ ךּ כּ לּ _ מּ _ נּ סּ _ ףּ פּ _ צּ קּ רּ שּ תּ וֹ בֿ כֿ פֿ אל",
    ),
    (
        '\u{FB50}',
        "ٱ ٱ ٻ ٻ ٻ ٻ پ پ پ پ ڀ ڀ ڀ ڀ ٺ ٺ ٺ ٺ ٿ ٿ ٿ ٿ ٹ ٹ ٹ ٹ ڤ ڤ ڤ ڤ ڦ ڦ ڦ ڦ ڄ ڄ ڄ ڄ ڃ ڃ ڃ ڃ چ چ چ چ ڇ ڇ ڇ ڇ ڍ ڍ \
         ڌ ڌ ڎ ڎ ڈ ڈ ژ ژ ڑ ڑ ک ک ک ک گ گ گ گ ڳ ڳ ڳ ڳ ڱ ڱ ڱ ڱ ں ں ڻ ڻ ڻ ڻ ۀ ۀ ہ ہ ہ ہ ھ ھ ھ ھ ے ے ۓ ۓ",
    ),
    (
        '\u{FBD3}',
        "ڭ ڭ ڭ ڭ ۇ ۇ ۆ ۆ ۈ ۈ ۇٴ ۋ ۋ ۅ ۅ ۉ ۉ ې ې ې ې ى ى ئا ئا ئە ئە ئو ئو ئۇ ئۇ ئۆ ئۆ ئۈ ئۈ ئې ئې ئې ئى ئى ئى ی ی ی ی",
    ),
    (
        '\u{FE70}',
        "ً ـً ٌ _ ٍ _ َ ـَ ُ ـُ ِ ـِ ّ ـّ ْ ـْ ء آ آ أ أ ؤ ؤ إ إ ئ ئ ئ ئ ا ا ب ب ب ب ة ة ت ت ت ت ث ث ث ث ج ج ج ج ح ح ح ح خ خ خ خ \
         د د ذ ذ ر ر ز ز س س س س ش ش ش ش ص ص ص ص ض ض ض ض ط ط ط ط ظ ظ ظ ظ ع ع ع ع غ غ غ غ ف ف ف ف ق ق ق ق ك ك ك ك ل ل ل ل \
         م م م م ن ن ن ن ه ه ه ه و و ى ى ي ي ي ي لآ لآ لأ لأ لإ لإ لا لا",
    ),
];

/// Adds `c`, as the plain letters it stands for when it is one of their joined forms.
fn push_plain(out: &mut String, c: char) {
    let whole = match c {
        '\u{FDF2}' => Some("الله"),
        '\u{FDFC}' => Some("ریال"),
        '\u{FB1D}'..='\u{FEFC}' => FORMS
            .iter()
            .rev()
            .find(|(from, _)| *from <= c)
            .and_then(|(from, all)| {
                let n = u32::from(c).checked_sub(u32::from(*from))?;
                all.split(' ').nth(usize::try_from(n).ok()?).filter(|w| *w != "_")
            }),
        _ => None,
    };
    match whole {
        Some(w) => out.push_str(w),
        None => out.push(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `shown`, left to right, one glyph a character, as it is read.
    fn read(shown: &str, from_right: bool) -> String {
        let pieces: Vec<String> = shown.chars().map(String::from).collect();
        let pieces: Vec<&str> = pieces.iter().map(String::as_str).collect();
        logical(&pieces, from_right)
    }

    /// The glyphs of `text` from left to right: what is drawn, by hand, for lines of one direction.
    fn back(text: &str) -> String {
        text.chars().rev().collect()
    }

    #[test]
    fn words_are_read_from_the_right_with_their_numbers_and_latin_names() {
        assert_eq!(read(&back("שלום עולם"), true), "שלום עולם");
        // the same in a page that is read from the left
        assert_eq!(read(&back("שלום עולם"), false), "שלום עולם");
        let cases = [
            // (what stands at the left of the paper, then what stands at its right; how it is read)
            (format!("1,234.50 {}", back("סכום")), "סכום 1,234.50"),
            (format!("12/05/2026 {}", back("תאריך")), "תאריך 12/05/2026"),
            (format!("50% {}", back("הנחה")), "הנחה 50%"),
            (format!("50 {} 12", back("עד")), "12 עד 50"),
            (format!("Excel 2016 {}", back("קובץ")), "קובץ Excel 2016"),
            (
                format!("{} Excel {}", back("חדש"), back("קובץ")),
                "קובץ Excel חדש",
            ),
            (format!("7 {}", back("مبلغ")), "مبلغ 7"),
            // after an Arabic letter the sign of a number is at its left on paper
            (format!("%50 {}", back("خصم")), "خصم 50%"),
            (format!("٣٫٥ {}", back("مجموع")), "مجموع ٣٫٥"),
        ];
        for (shown, text) in &cases {
            assert_eq!(read(shown, true), *text, "{shown}");
        }
        // in a page read from the left a Latin word stays where it is
        assert_eq!(
            read(&format!("Name: {} (a)", back("שלום")), false),
            "Name: שלום (a)"
        );
    }

    #[test]
    fn numbers_alone_are_read_from_the_right_with_their_sign() {
        for (shown, text) in [
            ("15.2-", Some("-15.2")),
            ("-15.2", Some("-15.2")),
            ("7 31/12/2025", Some("31/12/2025 7")),
            ("5%-", Some("-5%")),
            ("-", None),
            ("Excel 7-", None),
        ] {
            assert_eq!(numbers(shown).as_deref(), text, "{shown}");
        }
    }

    #[test]
    fn brackets_are_as_they_are_written_whichever_the_file_gives() {
        for shown in [")נטו( סכום", "(נטו) סכום"] {
            let words: Vec<String> = shown.split(' ').map(back).collect();
            let (first, second) = (words[0].as_str(), words[1].as_str());
            let line = format!("{first} {second}");
            assert_eq!(read(&line, true), "סכום (נטו)", "{shown}");
        }
    }

    #[test]
    fn joined_forms_are_plain_letters_and_marks_follow_their_letter() {
        // (initial, medial and final forms, and the lam-alef of one glyph)
        assert_eq!(read("\u{FEE2}\u{FEFC}\u{FEB3}", true), "سلام");
        assert_eq!(read("\u{FBFD}\u{FB8B}\u{FBFF}", true), "یژی");
        // beth with a dagesh, drawn after it from the left
        assert_eq!(read("א\u{5D1}\u{5BC}", true), "\u{5D1}\u{5BC}א");
        for (from, all) in FORMS {
            let last = u32::from(from) + all.split(' ').count() as u32 - 1;
            assert!([0xFB4F, 0xFBB1, 0xFBFF, 0xFEFC].contains(&last), "{last:x}");
        }
        assert_eq!(read("\u{FEFC}", true), "لا");
    }

    /// Any order of any characters is read whole.
    #[test]
    fn nothing_is_lost_from_a_line() {
        let of = [
            "א",
            "ب",
            "a",
            "1",
            "-",
            "%",
            " ",
            "(",
            ")",
            ".",
            "\u{5BC}",
            "\u{64E}",
            "٣",
            "é",
            "\u{1F600}",
            "€",
        ];
        let mut seed = 11u64;
        for _ in 0..4_000 {
            let mut line = Vec::new();
            for _ in 0..seed % 12 {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                line.push(of[(seed >> 40) as usize % of.len()]);
            }
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(99);
            for from_right in [true, false] {
                let sorted = |t: String| {
                    let mut c: Vec<char> = t.chars().map(|c| if c == ')' { '(' } else { c }).collect();
                    c.sort_unstable();
                    c
                };
                assert_eq!(
                    sorted(logical(&line, from_right)),
                    sorted(line.concat()),
                    "{line:?}"
                );
            }
        }
    }
}
