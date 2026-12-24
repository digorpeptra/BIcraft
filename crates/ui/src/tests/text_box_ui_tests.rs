//! Typing, moving, selecting and copying in the app's text boxes (`text_box.rs`) with Hebrew,
//! Arabic and mixed text: through the keyboard and the mouse, checked on what is painted, on the
//! text stored and on the accessibility tree.

use std::sync::Arc;

use bicraft_render::fallback::stand_in_each;
use egui::accesskit::{Role, TextDirection};
use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use egui::{Event, FontData, FontFamily, Galley, Key, Modifiers, PointerButton, Pos2, Shape, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::bidi_code::Code;
use crate::text_box::TextEdit;

/// Letters the bundled faces lack, each drawn as another one: the results do not depend on the
/// machine's fonts. `m` and `i` have widths of their own.
const LETTERS: [(char, char); 8] = [
    ('א', 'm'),
    ('ב', 'i'),
    ('ג', 'c'),
    ('ד', 'd'),
    ('ا', 'l'),
    ('ل', 'w'),
    ('م', 'o'),
    ('س', 'n'),
];

/// The texts every movement is tried on: Hebrew, Arabic, numbers, Latin words, brackets.
const TEXTS: [&str; 9] = [
    "אבגד",
    "אב גד",
    "سلام",
    "אב 2026",
    "אב 2026 גד",
    "Net אב 12 גד",
    "אב Net 12.5% גד",
    "אב (גד) [Net]",
    "Net",
];

struct Field {
    text: String,
    multiline: bool,
    code: Option<Code>,
    width: f32,
}

type Box = Harness<'static, Field>;

fn face(letters: Vec<u8>) -> impl Fn(&egui::Context) {
    move |ctx| {
        crate::fonts::install(ctx);
        let family = |family| InsertFontFamily {
            family,
            priority: FontPriority::Lowest,
        };
        ctx.add_font(FontInsert {
            name: "letters".into(),
            data: FontData::from_owned(letters.clone()),
            families: vec![family(FontFamily::Proportional), family(FontFamily::Monospace)],
        });
    }
}

fn shown(field: Field, install: impl Fn(&egui::Context) + 'static) -> Box {
    let mut started = false;
    let mut h = Harness::builder()
        .with_size(vec2(600.0, 300.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            move |ui, f: &mut Field| {
                if !started {
                    started = true;
                    install(ui.ctx());
                    ui.ctx().request_repaint();
                    return;
                }
                let e = if f.multiline {
                    TextEdit::multiline(&mut f.text)
                } else {
                    TextEdit::singleline(&mut f.text)
                };
                let e = e.desired_width(f.width).id(id());
                let name = ui.label("Name").id;
                let r = ui.add(match f.code {
                    Some(c) => e.code_editor().code(c),
                    None => e,
                });
                r.labelled_by(name);
            },
            field,
        );
    h.run_steps(4);
    h
}

fn id() -> egui::Id {
    egui::Id::unique("the-box")
}

/// A box with `text` and the keyboard, its caret at the end.
fn open(text: &str) -> Box {
    open_as(text, false, None, 400.0)
}

fn open_as(text: &str, multiline: bool, code: Option<Code>, width: f32) -> Box {
    let field = Field {
        text: text.into(),
        multiline,
        code,
        width,
    };
    let mut h = shown(field, face(stand_in_each("Letters", &LETTERS).unwrap()));
    h.ctx.memory_mut(|m| m.request_focus(id()));
    h.run_steps(2);
    h
}

fn key(h: &mut Box, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(2);
}

fn put(h: &mut Box, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(2);
}

/// The text, laid out as the box last painted it, and where.
fn painted(h: &Box) -> (Arc<Galley>, Pos2) {
    fn find(s: &Shape, text: &str) -> Option<(Arc<Galley>, Pos2)> {
        match s {
            Shape::Text(t) if t.galley.text() == text => Some((Arc::clone(&t.galley), t.pos)),
            Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
            _ => None,
        }
    }
    let text = &h.state().text;
    let mut shapes = h.output().shapes.iter();
    shapes
        .find_map(|s| find(&s.shape, text))
        .expect("the text is painted")
}

/// What is painted, from left to right on each line: the letters, told by their picture.
fn drawn(h: &Box) -> Vec<String> {
    let (galley, _) = painted(h);
    let mut known: Vec<([i32; 2], char)> = Vec::new();
    let font = galley.job.sections[0].format.font_id.clone();
    let of = |v: &egui::epaint::Vertex| [v.uv.x.round() as i32, v.uv.y.round() as i32];
    let all = "0123456789()[]%.'\",=+*/_ABCNSUMTetabcdlwonim".chars();
    for c in LETTERS.iter().map(|l| l.0).chain(all) {
        // a letter has a picture for each quarter of a pixel it can start at
        for quarter in 0..4 {
            let format = egui::TextFormat::simple(font.clone(), egui::Color32::BLACK);
            let mut job = egui::text::LayoutJob::default();
            job.append(&c.to_string(), quarter as f32 / 4.0, format);
            let alone = h.ctx.fonts_mut(|f| f.layout_job(job));
            let row = &alone.rows[0].visuals;
            if let Some(v) = row.mesh.vertices.get(row.glyph_vertex_range.start) {
                known.push((of(v), c));
            }
        }
    }
    let line = |row: &egui::epaint::text::PlacedRow| {
        let letters = row.visuals.glyph_vertex_range.clone();
        let mut quads: Vec<_> = row.visuals.mesh.vertices[letters].chunks(4).collect();
        quads.sort_by(|a, b| a[0].pos.x.total_cmp(&b[0].pos.x));
        let name = |q: &&[egui::epaint::Vertex]| known.iter().find(|k| k.0 == of(&q[0])).map_or('?', |k| k.1);
        quads.iter().map(name).collect::<String>()
    };
    galley.rows.iter().map(line).collect()
}

/// Where the caret is painted.
fn caret(h: &Box) -> Pos2 {
    let color = h.ctx.global_style().visuals.text_cursor.stroke.color;
    let found: Vec<Pos2> = h
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::LineSegment { points, stroke } if stroke.color == color && points[0].x == points[1].x => {
                Some(points[0].lerp(points[1], 0.5))
            }
            _ => None,
        })
        .collect();
    assert_eq!(found.len(), 1, "one caret: {found:?}");
    found[0]
}

/// The left and the right of character `i` as painted, in the window.
fn character(h: &Box, i: usize) -> egui::Rect {
    let (galley, at) = painted(h);
    let spans = crate::caret::spans(&galley, i..i + 1, false);
    let (row, x) = spans.first().expect("a character").clone();
    let row = &galley.rows[row];
    let left = at.x + row.pos.x;
    egui::Rect::from_min_max(
        pos2(left + x.start, at.y + row.min_y()),
        pos2(left + x.end, at.y + row.max_y()),
    )
}

fn button(h: &mut Box, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event_modifiers(
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        },
        modifiers,
    );
    h.run_steps(1);
}

fn click(h: &mut Box, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    button(h, pos, true, Modifiers::NONE);
    button(h, pos, false, Modifiers::NONE);
}

/// Long enough after the last click for the next one to be the first of its own.
fn wait(h: &mut Box) {
    h.run_steps(30);
}

fn drag(h: &mut Box, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.step();
    button(h, from, true, Modifiers::NONE);
    // a few points further and back: less is a click
    for at in [from.lerp(to, 0.5), to + vec2(12.0, 0.0), to] {
        h.hover_at(at);
        h.step();
    }
    button(h, to, false, Modifiers::NONE);
}

/// What Ctrl+C copies.
fn copied(h: &mut Box) -> Option<String> {
    h.event(Event::Copy);
    h.step();
    h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.5
}

/// The box draws a text as it is read, whether it has the keyboard or not.
#[test]
fn a_text_box_draws_its_text_in_reading_order() {
    for (text, want) in [
        ("אבגד", "דגבא"),
        ("אב גד", "דגבא"),
        ("אב 2026", "2026בא"),
        ("Net אב 12 גד", "Netדג12בא"),
        ("אב (גד) [Net]", "[Net](דג)בא"),
    ] {
        let mut h = open(text);
        assert_eq!(drawn(&h), [want], "{text} being edited");
        h.ctx.memory_mut(|m| m.surrender_focus(id()));
        h.run_steps(2);
        assert_eq!(drawn(&h), [want], "{text}");
    }
}

/// Typed from left to right in time, stored in that order, the caret follows on the left.
#[test]
fn typing_hebrew_goes_to_the_left() {
    let mut h = open("");
    let mut last = f32::INFINITY;
    for (i, c) in "אבגד".chars().enumerate() {
        put(&mut h, &c.to_string());
        let x = caret(&h).x;
        assert!(near(x, character(&h, i).left()), "after {c}: {x}");
        assert!(i == 0 || near(x, painted(&h).1.x), "at the left of the text: {x}");
        last = last.min(x);
    }
    assert_eq!(h.state().text, "אבגד");
    // a number goes to the right, then the text goes on at the left
    put(&mut h, " 1");
    put(&mut h, "2");
    assert!(near(caret(&h).x, character(&h, 6).right()));
    assert_eq!(drawn(&h), ["12דגבא"]);
    put(&mut h, " ");
    assert!(near(caret(&h).x, character(&h, 7).left()));
    key(&mut h, Key::Backspace, Modifiers::NONE);
    key(&mut h, Key::Backspace, Modifiers::NONE);
    assert_eq!(h.state().text, "אבגד 1");
}

/// Right goes to the right by one character each time and Left comes back, whatever the direction
/// of what they cross.
#[test]
fn arrows_go_where_they_point() {
    for text in TEXTS {
        let mut h = open(text);
        let len = text.chars().count();
        for _ in 0..=len {
            key(&mut h, Key::ArrowLeft, Modifiers::NONE);
        }
        let mut spots = vec![caret(&h).x];
        for _ in 0..len {
            key(&mut h, Key::ArrowRight, Modifiers::NONE);
            spots.push(caret(&h).x);
        }
        let mut edges: Vec<f32> = (0..len).map(|i| character(&h, i).left()).collect();
        edges.push((0..len).map(|i| character(&h, i).right()).fold(0.0, f32::max));
        edges.sort_by(f32::total_cmp);
        let same = spots.iter().zip(&edges).all(|(a, b)| near(*a, *b));
        assert!(same, "{text}: {spots:?} for {edges:?}");
        for x in spots.iter().rev().skip(1) {
            key(&mut h, Key::ArrowLeft, Modifiers::NONE);
            assert!(near(caret(&h).x, *x), "{text}, back");
        }
    }
}

/// What is typed after an arrow goes beside the character the arrow crossed.
#[test]
fn typing_after_an_arrow_goes_where_the_caret_is() {
    use Key::{ArrowLeft as L, ArrowRight as R};
    for (text, side, back, typed, want) in [
        ("Net אב", (R, L), 1, "ג", "Net אגב"),
        ("(אב)", (R, L), 1, "ג", "(גאב)"),
        ("(אב)", (R, L), 2, "ג", "(אגב)"),
        // the number is at the left
        ("אב 2026", (L, R), 3, "x", "אב 202x6"),
        ("אב 2026", (L, R), 5, "ג", "אבג 2026"),
    ] {
        let mut h = open(text);
        for _ in 0..10 {
            key(&mut h, side.0, Modifiers::NONE);
        }
        for _ in 0..back {
            key(&mut h, side.1, Modifiers::NONE);
        }
        put(&mut h, typed);
        assert_eq!(h.state().text, want, "{text}, {back}");
    }
}

#[test]
fn home_and_end_are_where_reading_starts_and_ends() {
    let mut h = open("אב Net 12");
    key(&mut h, Key::Home, Modifiers::NONE);
    assert!(near(caret(&h).x, character(&h, 0).right()));
    key(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(h.state().text, "ב Net 12");
    key(&mut h, Key::End, Modifiers::NONE);
    assert!(near(caret(&h).x, painted(&h).1.x), "the left of the text");
    put(&mut h, "ג");
    assert_eq!(h.state().text, "ב Net 12ג");
    key(&mut h, Key::Home, Modifiers::SHIFT);
    assert_eq!(copied(&mut h).as_deref(), Some("ב Net 12ג"));
}

#[test]
fn word_jumps_go_to_the_side_of_the_next_word() {
    let mut h = open("אב גד Net 12");
    // Net 12 | גד | אב
    let stops = [
        character(&h, 11).right(),
        character(&h, 8).right(),
        character(&h, 3).right(),
        character(&h, 0).right(),
    ];
    for _ in 0..12 {
        key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    }
    let mut seen = Vec::new();
    for _ in 0..4 {
        key(&mut h, Key::ArrowRight, Modifiers::CTRL);
        seen.push(caret(&h).x);
    }
    let mut stops = stops.to_vec();
    stops.sort_by(f32::total_cmp);
    assert!(
        seen.iter().zip(&stops).all(|(a, b)| near(*a, *b)),
        "{seen:?} for {stops:?}"
    );
    // with Shift, the word crossed is selected
    key(&mut h, Key::ArrowLeft, Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(copied(&mut h).as_deref(), Some("אב"));
}

/// A click puts the caret at the side of the character it is nearest to, and a drag over one
/// character selects that one and paints it alone.
#[test]
fn the_mouse_takes_the_character_under_it() {
    for text in TEXTS {
        for (i, c) in text.chars().enumerate() {
            let mut h = open(text);
            let r = character(&h, i);
            let (y, w) = (r.center().y, r.width());
            click(&mut h, pos2(r.left() + w * 0.2, y));
            assert!(near(caret(&h).x, r.left()), "{text}, left of {c}");
            wait(&mut h);
            click(&mut h, pos2(r.right() - w * 0.2, y));
            assert!(near(caret(&h).x, r.right()), "{text}, right of {c}");
            wait(&mut h);
            drag(&mut h, pos2(r.left() + w * 0.3, y), pos2(r.right() - w * 0.3, y));
            assert_eq!(copied(&mut h), Some(c.to_string()), "{text}");
            let (galley, at) = painted(&h);
            let fill = h.ctx.global_style().visuals.selection.bg_fill;
            let mesh = &galley.rows[0].visuals.mesh;
            let selected = mesh.vertices.iter().filter(|v| v.color == fill);
            let xs: Vec<f32> = selected.map(|v| at.x + v.pos.x).collect();
            assert_eq!(xs.len(), 4, "{text}: one stretch");
            assert!(
                xs.iter().all(|x| near(*x, r.left()) || near(*x, r.right())),
                "{text}: {c}"
            );
        }
    }
}

/// A selection is one stretch of the text, which may be drawn in several places.
#[test]
fn a_drag_across_directions_copies_what_is_read_between() {
    let mut h = open("אב 2026 גד");
    // from the right of the first letter to the middle of the number
    let from = character(&h, 0).right_center() + vec2(-0.5, 0.0);
    let to = character(&h, 5).left_center() + vec2(0.5, 0.0);
    drag(&mut h, from, to);
    assert_eq!(copied(&mut h).as_deref(), Some("אב 20"));
    // Shift and a click move its end
    let end = character(&h, 9).left_center() + vec2(0.5, 0.0);
    wait(&mut h);
    h.hover_at(end);
    h.step();
    button(&mut h, end, true, Modifiers::SHIFT);
    button(&mut h, end, false, Modifiers::SHIFT);
    assert_eq!(copied(&mut h).as_deref(), Some("אב 2026 גד"));
    // Left goes to its left side, without a selection
    key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(copied(&mut h), None);
    assert!(near(caret(&h).x, character(&h, 9).left()));
}

#[test]
fn clicks_select_the_word_then_the_line() {
    let text = "אב (גד) Net 12";
    for (i, word) in [
        (0, "אב"),
        (1, "אב"),
        (4, "גד"),
        (5, "גד"),
        (8, "Net"),
        (10, "Net"),
        (12, "12"),
    ] {
        let mut h = open(text);
        for side in [0.2, 0.8] {
            let r = character(&h, i);
            let at = pos2(r.left() + r.width() * side, r.center().y);
            click(&mut h, at);
            click(&mut h, at);
            assert_eq!(copied(&mut h).as_deref(), Some(word), "character {i}");
            click(&mut h, at);
            assert_eq!(copied(&mut h).as_deref(), Some(text));
            wait(&mut h);
        }
    }
}

#[test]
fn cut_paste_and_undo_keep_the_order_of_the_text() {
    let mut h = open("אב 12 גד");
    key(&mut h, Key::Home, Modifiers::NONE);
    for _ in 0..3 {
        key(&mut h, Key::ArrowLeft, Modifiers::SHIFT);
    }
    h.event(Event::Cut);
    h.run_steps(2);
    assert_eq!(h.state().text, "12 גד");
    key(&mut h, Key::End, Modifiers::NONE);
    h.event(Event::Paste(" אב".into()));
    h.run_steps(2);
    assert_eq!(h.state().text, "12 גד אב");
    key(&mut h, Key::Z, Modifiers::COMMAND);
    key(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(h.state().text, "אב 12 גד");
}

/// An arrow that comes in the same frame as a letter, and before it, moves over the new text.
#[test]
fn keys_of_one_frame_are_read_in_their_order() {
    let mut h = open("אב");
    let arrow = |pressed| Event::Key {
        key: Key::ArrowRight,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    for e in [
        Event::Text("ג".into()),
        arrow(true),
        arrow(false),
        arrow(true),
        Event::Text("ד".into()),
    ] {
        h.input_mut().events.push(e);
    }
    h.run_steps(3);
    assert_eq!(h.state().text, "אדבג");
}

/// Over several lines, wrapped or not, up and down keep their place across, and each line starts
/// at its right.
#[test]
fn a_text_of_several_lines() {
    let mut h = open_as("אב גד\nNet אב\nגדגד", true, None, 400.0);
    key(&mut h, Key::Home, Modifiers::CTRL);
    let start = caret(&h);
    assert!(near(start.x, character(&h, 0).right()));
    key(&mut h, Key::ArrowDown, Modifiers::NONE);
    let second = caret(&h);
    assert!(second.y > start.y + 5.0);
    key(&mut h, Key::ArrowDown, Modifiers::NONE);
    assert!(caret(&h).y > second.y + 5.0);
    key(&mut h, Key::ArrowUp, Modifiers::NONE);
    key(&mut h, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(caret(&h), start, "back at the first line, at the same place");
    // past the left of the first line: the start of the second, read from left to right
    key(&mut h, Key::End, Modifiers::NONE);
    key(&mut h, Key::ArrowLeft, Modifiers::NONE);
    assert!(near(caret(&h).x, character(&h, 6).left()));
    put(&mut h, "x");
    assert_eq!(h.state().text, "אב גד\nxNet אב\nגדגד");

    let mut h = open_as("אבאב גדגד 2026 אבאב גדגד", true, None, 60.0);
    let lines = drawn(&h);
    assert!(lines.len() > 1, "{lines:?}");
    assert_eq!(lines.concat().chars().count(), 20);
    let r = character(&h, 5);
    click(&mut h, r.right_center() - vec2(r.width() * 0.2, 0.0));
    put(&mut h, "ב");
    assert_eq!(h.state().text, "אבאב בגדגד 2026 אבאב גדגד");
}

/// A field too narrow for its text shows the part the caret is in.
#[test]
fn a_long_text_scrolls_to_the_caret() {
    let mut h = open_as(&"אבגד ".repeat(20), false, None, 80.0);
    let field = h.get_by_role(Role::TextInput).rect();
    for k in [Key::End, Key::Home, Key::End] {
        key(&mut h, k, Modifiers::NONE);
        let at = caret(&h);
        assert!(field.expand(1.0).contains(at), "{k:?}: {at:?} in {field:?}");
        // the text ends at its left
        assert_eq!(at.x < field.center().x, k == Key::End, "{k:?}: {at:?}");
    }
}

/// The syntax of a formula stays from left to right, each name and string in its own direction.
#[test]
fn a_formula_never_looks_reordered() {
    for (code, text, want) in [
        (Code::Dax, "SUM('אב'[גד 12]) + 1", "SUM('בא'[12דג])+1"),
        (Code::Dax, "[אב] + [גד]", "[בא]+[דג]"),
        (Code::Dax, "1 // אב 2", "1//2בא"),
        (Code::Dax, "אב = \"גד (12)\"", "בא=\"(12)דג\""),
        (Code::M, "[אב = 1, גד = [אב]]", "[בא=1,דג=[בא]]"),
        (Code::M, "[אב = 1, גד = 2]", "[בא=1,דג=2]"),
    ] {
        let mut h = open_as(text, true, Some(code), 400.0);
        assert_eq!(drawn(&h), [want]);
        // each character is still taken by the mouse where it is drawn
        for (i, c) in text.chars().enumerate() {
            let r = character(&h, i);
            let y = r.center().y;
            drag(&mut h, pos2(r.left() + 1.0, y), pos2(r.right() - 1.0, y));
            assert_eq!(copied(&mut h), Some(c.to_string()), "{text}");
            wait(&mut h);
        }
    }
}

/// A screen reader is given the text, the selection and the words in the order they are read.
#[test]
fn the_accessibility_tree_has_the_text_as_it_is_read() {
    let text = "אב 2026 גד";
    let mut h = open(text);
    key(&mut h, Key::Home, Modifiers::NONE);
    for _ in 0..2 {
        key(&mut h, Key::ArrowLeft, Modifiers::SHIFT);
    }
    let node = h.get_by_role(Role::TextInput);
    let node = node.accesskit_node();
    assert_eq!(node.value().as_deref(), Some(text));
    let selected = node.text_selection().expect("a selection");
    assert_eq!(selected.text(), "אב");
    let run = node
        .children()
        .find(|c| c.role() == Role::TextRun)
        .expect("a row");
    assert_eq!(run.data().text_direction(), Some(TextDirection::RightToLeft));
    let first = run.data().character_positions().expect("positions")[0];
    assert!(
        first.abs() < 0.5,
        "the first letter is at the start of the row: {first}"
    );
}

/// Arabic with a face that joins its letters, when the machine has one of these.
#[test]
fn joined_letters_and_ligatures_are_taken_one_by_one() {
    let faces = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "C:/Windows/Fonts/segoeui.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    let Some(font) = faces.iter().find_map(|f| std::fs::read(f).ok()) else {
        eprintln!("skipped: no Arabic face");
        return;
    };
    // the second has two letters drawn as one, twice
    for text in ["محمد", "سلام لا", "بَيت 12", "لاا"] {
        let field = Field {
            text: text.into(),
            multiline: false,
            code: None,
            width: 400.0,
        };
        let mut h = shown(field, face(font.clone()));
        h.ctx.memory_mut(|m| m.request_focus(id()));
        h.run_steps(2);
        let letters: Vec<(usize, char)> = text
            .chars()
            .enumerate()
            .filter(|(_, c)| !bicraft_render::bidi::follows(*c))
            .collect();
        // each at the left of the one before it, as wide as something
        let mut last = f32::INFINITY;
        for (i, c) in letters.iter().filter(|(_, c)| !c.is_ascii()) {
            let r = character(&h, *i);
            assert!(r.width() > 1.0, "{text}: {c} has {r:?}");
            assert!(r.right() <= last + 1.0, "{text}: {c}");
            last = r.left();
        }
        if text == "لاا" {
            // the last letter is apart: a third of the others' picture is not taken for it
            let font = painted(&h).0.job.sections[0].format.font_id.clone();
            let alone = h.ctx.fonts_mut(|f| {
                let g = f.layout_no_wrap("ا".into(), font, egui::Color32::BLACK);
                g.size().x
            });
            let widths = [0, 1, 2].map(|i| character(&h, i).width());
            assert!(
                near(widths[2], alone) && near(widths[0], widths[1]),
                "{widths:?}, {alone}"
            );
        }
        for (i, c) in letters {
            let r = character(&h, i);
            let y = r.center().y;
            drag(&mut h, pos2(r.left() + 0.5, y), pos2(r.right() - 0.5, y));
            let got = copied(&mut h).unwrap_or_default();
            assert!(
                got.starts_with(c) && got.chars().skip(1).all(bicraft_render::bidi::follows),
                "{text}: {got}"
            );
            wait(&mut h);
        }
    }
}

/// The app's own fields: the formula bar and the Data pane's search.
#[test]
fn the_formula_bar_and_a_search_box_are_edited_where_they_are_drawn() {
    use super::formula_ui_tests::{focus_end, open, pick_total, press, type_text};
    let mut h = open(false);
    face(stand_in_each("Letters", &LETTERS).unwrap())(&h.ctx);
    pick_total(&mut h);
    focus_end(&mut h);
    type_text(&mut h, " + [אב 12] ");
    let left = |h: &Harness<'_, crate::App>, text: &str, i: usize| {
        let found = h.output().shapes.iter().find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.text() == text => Some(Arc::clone(&t.galley)),
            _ => None,
        });
        crate::caret::spans(&found.expect("painted"), i..i + 1, false)[0]
            .1
            .start
    };
    let text = h.state().formula.text.clone();
    assert_eq!(text, "Total = SUM(Sales[Amount]) + [אב 12] ");
    let at = |c: char| text.chars().position(|x| x == c).unwrap();
    let plus = at('+');
    // + [ 12 bet alef ]
    let order: Vec<f32> = [
        plus,
        plus + 2,
        at('1'),
        at('2'),
        at('ב'),
        at('א'),
        text.chars().count() - 2,
    ]
    .iter()
    .map(|i| left(&h, &text, *i))
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    // over the space, the bracket and alef
    for _ in 0..3 {
        press(&mut h, Key::ArrowLeft, Modifiers::NONE);
    }
    type_text(&mut h, "ג");
    assert_eq!(h.state().formula.text, "Total = SUM(Sales[Amount]) + [אגב 12] ");
    press(&mut h, Key::Escape, Modifiers::NONE);

    h.get_by_label("Search the fields").click();
    super::backstage_tests::steps(&mut h, 3);
    type_text(&mut h, "אב 12");
    press(&mut h, Key::Home, Modifiers::NONE);
    press(&mut h, Key::ArrowLeft, Modifiers::NONE);
    type_text(&mut h, "ג");
    assert_eq!(h.state().panes.search, "אגב 12");
    assert!(
        left(&h, "אגב 12", 4) < left(&h, "אגב 12", 0),
        "the number is at the left"
    );
}

/// Boxes that take their name from their place or from a salt are followed too.
#[test]
fn boxes_without_a_name_of_their_own_are_followed() {
    for salted in [false, true] {
        let mut started = false;
        let install = face(stand_in_each("Letters", &LETTERS).unwrap());
        let mut h = Harness::builder().with_size(vec2(600.0, 200.0)).build_ui_state(
            move |ui, texts: &mut [String; 2]| {
                if !started {
                    started = true;
                    install(ui.ctx());
                    return ui.ctx().request_repaint();
                }
                for (i, text) in texts.iter_mut().enumerate() {
                    let name = ui.label(format!("Name {i}")).id;
                    let e = TextEdit::singleline(text);
                    let e = if salted { e.id_salt(("box", i)) } else { e };
                    ui.add(e).labelled_by(name);
                }
            },
            ["אבג".to_string(), "אבג".to_string()],
        );
        h.run_steps(4);
        h.get_by_label("Name 1").click();
        h.get_all_by_role(Role::TextInput).last().unwrap().click();
        h.run_steps(3);
        for (k, typed) in [(Key::Home, ""), (Key::ArrowLeft, "ד")] {
            h.key_press(k);
            h.run_steps(2);
            h.event(Event::Text(typed.into()));
            h.run_steps(2);
        }
        assert_eq!(h.state()[0], "אבג");
        assert_eq!(h.state()[1], "אדבג", "salted: {salted}");
    }
}

/// What an input method is composing is not painted as a selection, and ends up in its place.
#[test]
fn an_input_method_composes_hebrew() {
    let mut h = open("אב 12");
    key(&mut h, Key::Home, Modifiers::NONE);
    h.event(Event::Ime(egui::ImeEvent::Preedit {
        text: "גד".into(),
        active_range_chars: None,
    }));
    h.run_steps(2);
    assert_eq!(h.state().text, "גדאב 12");
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    let (galley, _) = painted(&h);
    assert!(
        galley.rows[0]
            .visuals
            .mesh
            .vertices
            .iter()
            .all(|v| v.color != fill)
    );
    h.event(Event::Ime(egui::ImeEvent::Commit("גד".into())));
    h.run_steps(2);
    assert_eq!(h.state().text, "גדאב 12");
    assert!(near(caret(&h).x, character(&h, 1).left()));
}
