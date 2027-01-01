//! Days, months and hours written as texts: what is recognised, and what is not.

use super::*;

fn texts(l: &[&str]) -> Vec<String> {
    l.iter().map(|t| (*t).to_string()).collect()
}

#[test]
fn days_and_months_are_known_in_every_language_of_the_interface() {
    for culture in [
        "en-US", "fr-FR", "de-DE", "es-ES", "it-IT", "nl-NL", "pt-BR", "ja-JP", "zh-CN",
    ] {
        let l = Locale::find(culture).unwrap();
        // a model in another language than its names
        for asked in [Some(culture), Some("sv-SE"), None] {
            let days = texts(l.names().days);
            assert_eq!(
                recognise(&days, asked),
                Some((Kind::Days, (0..7).collect())),
                "{culture} {asked:?}"
            );
            let months = texts(&l.names().months[..12]);
            let (kind, places) = recognise(&months, asked).unwrap();
            assert_eq!(kind, Kind::Months, "{culture} {asked:?}");
            assert!(places.is_sorted() && places.len() == 12, "{culture}: {places:?}");
        }
    }
}

#[test]
fn abbreviations_and_case_are_read() {
    let (kind, places) = recognise(&texts(&["MON", "sun", " Tue ", "Wed."]), None).unwrap();
    assert_eq!((kind, places), (Kind::Days, vec![1, 0, 2, 3]));
    let (kind, places) = recognise(&texts(&["févr.", "janv.", "déc."]), Some("fr-FR")).unwrap();
    assert_eq!((kind, places), (Kind::Months, vec![2, 1, 12]));
}

#[test]
fn hours_are_numbers() {
    let read = |l: &[&str]| recognise(&texts(l), None);
    assert_eq!(read(&["9h", "10h", "0h"]), Some((Kind::Hours, vec![9, 10, 0])));
    assert_eq!(
        read(&["9 AM", "12 am", "12 p.m.", "1 PM"]),
        Some((Kind::Hours, vec![9, 0, 12, 13]))
    );
    assert_eq!(read(&["8:00", "17:00"]), Some((Kind::Hours, vec![8, 17])));
    // not hours: past a day, half hours, a year
    for l in [
        &["9", "25"][..],
        &["8:30", "9:00"],
        &["2025", "2026"],
        &["13 pm", "1 pm"],
    ] {
        assert_eq!(read(l), None, "{l:?}");
    }
}

#[test]
fn nothing_is_guessed() {
    let read = |l: &[&str], c| recognise(&texts(l), c);
    // one value that is no day, one name alone
    assert_eq!(read(&["Monday", "Tuesday", "Holiday"], None), None);
    assert_eq!(read(&["Monday"], None), None);
    // French `mar.` is Tuesday (mardi) and is not the start of a list of months
    assert_eq!(
        read(&["lun.", "mar."], Some("fr-FR")).map(|x| x.0),
        Some(Kind::Days)
    );
    assert_eq!(read(&["", "x"], None), None);
}
