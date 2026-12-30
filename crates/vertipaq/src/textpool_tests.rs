use super::*;
use crate::encode::{EncodeOptions, encode_coded};
use crate::system::{
    AttributeHierarchyOptions, Collation, build_attribute_hierarchy_with, build_text_hierarchy, text_places,
};
use crate::{CodedColumn, FIRST_DATA_ID, GrowingColumn, LogicalType, Rows};

fn in_turn(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    (0..n).for_each(task);
    true
}

fn rows_of(texts: &[&str]) -> TextRows {
    let mut rows = TextRows::kept_apart(texts.len());
    assert!(texts.iter().all(|t| rows.push_tagged(text_tag(t.as_bytes()), t)));
    rows
}

/// The texts a pool takes from a buffer are those of the new codes, whatever is left out: nothing, a text
/// here and there (the buffer stays), or most of them (the others are copied).
#[test]
fn a_pool_holds_the_new_texts_of_each_buffer() {
    let mut pool = TextPool::default();
    let mut want: Vec<String> = Vec::new();
    let mut tags = Vec::new();
    let (mut stayed, mut copied) = (0, 0);
    for round in 0..60usize {
        let texts: Vec<String> = (0..round * 3)
            .map(|i| format!("{}{round} {i}", "é".repeat(i % 3)))
            .collect();
        let every = [usize::MAX, 40, 2, 1][round % 4];
        // the code of a text met before is a smaller one
        let mut next = pool.len() + 1;
        let mut codes = Vec::new();
        for (i, t) in texts.iter().enumerate() {
            if i % every == every - 1 {
                codes.push(1);
                continue;
            }
            codes.push(next as u32);
            next += 1;
            want.push(t.clone());
        }
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let (first, second) = codes.split_at(codes.len() / 2);
        let taken = Taken::new(rows_of(&texts), &[first, second], pool.len() + 1);
        stayed += usize::from(taken.runs.len() > 1);
        copied += usize::from(taken.buffer.ends.len() < texts.len());
        tags.extend(taken.tags.iter().copied());
        pool.push(taken);
        assert_eq!(pool.len(), want.len());
    }
    assert!(stayed > 3 && copied > 3, "{stayed} {copied}");
    assert!(pool.iter().eq(want.iter().map(String::as_str)));
    assert_eq!(pool.get(want.len()), None);
    // in capitals, each at its place
    let capitals = |t: &mut [u8]| t.make_ascii_uppercase();
    let recased = pool
        .recased(capitals, |t, out| out.push_str(&t.to_uppercase()))
        .unwrap();
    assert!(
        recased.iter().eq(want
            .iter()
            .map(|t| t.to_uppercase())
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str))
    );
    // the same, where they are, from any place to any other
    for (from, to) in [
        (0, want.len()),
        (7, 8),
        (13, 1_000),
        (want.len() - 3, usize::MAX),
        (9, 9),
        (usize::MAX, 3),
    ] {
        let mut some = Vec::new();
        for block in pool.blocks(from..to) {
            let mut start = block.start;
            for end in block.ends {
                let text = &block.all[(start + block.gap) as usize..*end as usize];
                some.push(std::str::from_utf8(text).unwrap());
                start = *end;
            }
        }
        let to = to.min(want.len());
        assert_eq!(some, want.get(from.min(to)..to).unwrap(), "{from}..{to}");
    }
    assert_eq!(pool.text_bytes(), want.iter().map(String::len).sum::<usize>());
    assert!(
        tags.iter()
            .eq(&want.iter().map(|t| text_tag(t.as_bytes())).collect::<Vec<_>>())
    );
    let cells = pool.cells();
    let made: Vec<CellValue> = want.into_iter().map(CellValue::Text).collect();
    assert_eq!(
        (cells.first(), &cells[1..]),
        (Some(&CellValue::Null), made.as_slice())
    );
}

/// Texts are apart when no two are the same but for the case of ASCII letters: tags that are the same, of
/// texts that differ, prove nothing either way.
#[test]
fn texts_are_apart_when_none_is_another_but_for_its_case() {
    let mut texts: Vec<String> = (0..700).map(|i| format!("Scene {}É", i * 7)).collect();
    // `tag`: that of each text, and one that says little
    let apart = |texts: &[String], tag: fn(&[u8]) -> u32| {
        let tags: Vec<u32> = texts.iter().map(|t| tag(t.as_bytes())).collect();
        let (first, second) = tags.split_at(100);
        all_apart(
            &[first, &[], second],
            |i| texts.get(i).map(|t| t.as_bytes()),
            &in_turn,
        )
        .unwrap()
    };
    let few: fn(&[u8]) -> u32 = |t| (text_tag(t) % 300) << 20;
    assert!(apart(&texts, text_tag) && apart(&texts, few));
    // too many of one tag to be compared: not known
    assert!(!apart(&texts, |_| 7));
    // another letter for `É`: not a case that en-US folds
    texts.push("scene 7é".into());
    assert!(apart(&texts, text_tag) && apart(&texts, few));
    for again in ["scene 7É", "Scene 4893É"] {
        texts.push(again.into());
        assert!(!apart(&texts, text_tag) && !apart(&texts, few), "{again}");
        texts.pop();
    }
}

/// A column of texts left where they were read has the files and the hierarchy of the same texts held one by
/// one, blanks or not, whatever letters they have; a text that cannot be stored is refused with the same row.
#[test]
fn texts_where_they_were_read_are_encoded_as_cells_are() {
    let letters = ["ab", "\u{416}é", "x😀-", "Zz"];
    for round in 0..24usize {
        let (mut growing, mut cells) = (GrowingColumn::default(), Vec::new());
        for part in 0..3usize {
            let mut rows = TextRows::kept_apart(200);
            for i in 0..120 + round * 9 {
                let n = (part * 1000 + i) * 7919 % 100_003;
                if round % 2 == 1 && i % 11 == 3 {
                    rows.push_blank();
                    cells.push(CellValue::Null);
                    continue;
                }
                let text = format!(
                    "{}{n}{}",
                    letters[(round / 2) % 4].repeat(n % 4),
                    &"tail"[..n % 5]
                );
                assert!(rows.push_tagged(text_tag(text.as_bytes()), &text));
                cells.push(CellValue::Text(text));
            }
            growing.append(Rows::Texts(rows), &in_turn).unwrap();
        }
        if round > 21 {
            let bad = ["\0", "a\0b"][round - 22];
            let mut rows = TextRows::default();
            assert!(rows.push(bad));
            growing.append(Rows::Texts(rows), &in_turn).unwrap();
            cells.push(CellValue::Text(bad.into()));
        }
        let pooled = growing.finish(&in_turn).unwrap();
        let texts = pooled.pool().expect("texts where they were read");
        let held = CodedColumn::from_values(cells).unwrap();
        let options = EncodeOptions {
            max_page_chars: 700,
            segment_rows: 100,
            ..EncodeOptions::default()
        };
        let encode = |c: &CodedColumn| encode_coded(c, LogicalType::String, &options);
        let (a, b) = (encode(&pooled), encode(&held));
        assert_eq!(a, b, "round {round}");
        assert_eq!(a.is_err(), round > 21);
        // (cells copied into a pool are encoded as they are)
        let copied = TextPool::of_column(&held).unwrap();
        let in_pool = crate::encode_texts_on(&held, &copied, &options, &in_turn);
        assert_eq!(in_pool, b, "round {round}, copied");
        let blank = held.first_row(0).is_some();
        let ids = (FIRST_DATA_ID..)
            .zip(&held.distinct()[1..])
            .map(|(id, v)| (id, v.clone()));
        let entries: Vec<_> = blank
            .then_some((2, CellValue::Null))
            .into_iter()
            .chain(ids)
            .collect();
        for culture in ["en-US", "fr-FR", "da-DK"] {
            let collation = Collation::for_culture(culture);
            let of = AttributeHierarchyOptions::default();
            let want = build_attribute_hierarchy_with(&entries, &collation, &of).unwrap();
            assert_eq!(
                build_text_hierarchy(texts, text_places(texts, &collation), blank).unwrap(),
                want,
                "{culture}"
            );
        }
    }
}
