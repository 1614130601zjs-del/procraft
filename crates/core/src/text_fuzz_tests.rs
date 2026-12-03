//! Text editing hammered with random words (Latin, Chinese, Japanese and Korean, emoji and their
//! joins, combining marks, right to left, every kind of line break), random letters chosen (in
//! and out of range, either way round) and random style changes (numbers out of range, names no
//! font has): no call panics, and what comes back stays in range (#491).

use std::panic::{AssertUnwindSafe, catch_unwind};

use procraft_engine::document::TextRun;

use crate::text::{TextAlignment, TextInfo, TextRunInfo, TextSide};
use crate::{CanvasSession, TextStyleChange};

/// A small random source (xorshift64), the same run for the same seed.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// 0 to `n` - 1.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }

    /// A number as the interface sends it (0..1 or -1..1) most of the time, else one of the
    /// awkward ones.
    fn number(&mut self) -> f32 {
        if self.one_in(4) { self.pick(AWKWARD) } else { (self.below(2001) as f32 - 1000.0) / 1000.0 }
    }

    /// A place in a text `count` characters long, sometimes past its end or far past it.
    fn place(&mut self, count: usize) -> u32 {
        match self.below(10) {
            0 => u32::MAX,
            1 => (count + 1 + self.below(5)) as u32,
            _ => self.below(count + 1) as u32,
        }
    }
}

/// Pieces of text typed: words, scripts the bundled face lacks, emoji made of several characters,
/// marks with nothing to sit on, controls, every line break, letters that grow in capitals.
const PIECES: &[&str] = &[
    "a",
    "Text",
    "Hi",
    " ",
    "  ",
    "\t",
    "你好",
    "中文字",
    "编辑样式",
    "日本語のテキスト",
    "한국어",
    "𠀀𪚥",
    "😀",
    "👍🏽",
    "👨\u{200d}👩\u{200d}👧\u{200d}👦",
    "🇨🇳",
    "❤\u{fe0f}",
    "e\u{301}",
    "\u{301}",
    "\u{200d}",
    "\u{fe0f}",
    "\u{feff}",
    "\u{0}",
    "\u{e000}",
    "\n",
    "\r\n",
    "\r",
    "\u{2029}",
    "\u{2028}",
    "\u{85}",
    "مرحبا",
    "שלום",
    "abc مرحبا def",
    "ß",
    "ŉ",
    "ﬁ",
    "ﷺ",
    "İ",
    "ǅ",
];

/// Numbers out of range, at its ends, or not numbers at all.
const AWKWARD: &[f32] = &[
    0.0,
    -0.0,
    1.0,
    -1.0,
    2.0,
    -5.0,
    1e-7,
    f32::MIN_POSITIVE,
    1e9,
    -1e9,
    f32::MAX,
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
];

/// Typefaces asked for: the bundled one, the generic ones, imported files that aren't there (one
/// trying to climb out of the fonts folder), and names no font has (a translated style name too).
const FONTS: &[&str] = &[
    "inter",
    "sans-serif",
    "serif",
    "monospace",
    "sans-serif-smallcaps",
    "",
    "file:",
    "file:../../secret.ttf",
    "file:C:\\nowhere\\x.ttc#3",
    "file:x.ttf#99999999999999",
    "常规",
    "no such font",
];

const STYLES: &[&str] = &["Regular", "Italic", "Thin", "Medium", "Bold Italic", "Black Italic", "常规", "", "bold"];

/// A size, as the slider gives it (1 to 2000 pixels) most of the time; now and then a very big
/// one or an awkward one.
fn size(rng: &mut Rng) -> f32 {
    match rng.below(30) {
        0 => rng.pick(AWKWARD),
        1 => 600.0,
        _ => 1.0 + rng.below(120) as f32,
    }
}

fn change(rng: &mut Rng) -> TextStyleChange {
    match rng.below(10) {
        0 => TextStyleChange::Font { family: rng.pick(FONTS).to_owned() },
        1 => TextStyleChange::Style { name: rng.pick(STYLES).to_owned() },
        2 => TextStyleChange::Size { size: size(rng) },
        3 => TextStyleChange::Kerning { value: rng.number() },
        4 => TextStyleChange::Tracking { value: rng.number() },
        5 => TextStyleChange::Baseline { value: rng.number() },
        6 => TextStyleChange::Opacity { value: rng.number() },
        7 => TextStyleChange::Underline { on: rng.one_in(2) },
        8 => TextStyleChange::Outline { on: rng.one_in(2) },
        _ => TextStyleChange::Colour { r: rng.number(), g: rng.number(), b: rng.number() },
    }
}

/// Up to `most` pieces, one after another.
fn words(rng: &mut Rng, most: usize) -> String {
    (0..rng.below(most + 1)).map(|_| rng.pick(PIECES)).collect()
}

fn base(rng: &mut Rng) -> TextInfo {
    TextInfo {
        text: words(rng, 6),
        font: rng.pick(FONTS).to_owned(),
        style: rng.pick(STYLES).to_owned(),
        size: size(rng),
        kerning: rng.number(),
        tracking: rng.number(),
        leading: rng.number(),
        baseline: rng.number(),
        opacity: rng.number(),
        align: rng.pick(&[TextAlignment::Left, TextAlignment::Center, TextAlignment::Right, TextAlignment::Justify]),
        underline: rng.one_in(3),
        outline: rng.one_in(3),
        vertical: rng.one_in(6),
        all_caps: rng.one_in(5),
        r: rng.number(),
        g: rng.number(),
        b: rng.number(),
        x: if rng.one_in(10) { rng.pick(AWKWARD) } else { rng.below(300) as f32 },
        y: if rng.one_in(10) { rng.pick(AWKWARD) } else { rng.below(300) as f32 },
        width: match rng.below(8) {
            0 => rng.pick(AWKWARD),
            1 => 0.5,
            2 | 3 => 0.0,
            _ => rng.below(400) as f32,
        },
        runs: Vec::new(),
    }
}

/// Runs of random lengths and looks for `text` (covering it or not).
fn runs(rng: &mut Rng, text: &str) -> Vec<TextRunInfo> {
    let count = text.chars().count();
    let mut left = count + if rng.one_in(4) { rng.below(3) } else { 0 };
    let mut out = Vec::new();
    while left > 0 && out.len() < 6 {
        let len = 1 + rng.below(left);
        left -= len;
        let mut run = TextRun { len: len as u32, ..TextRun::default() };
        change(rng).apply(&mut run);
        out.push(TextRunInfo::from(&run));
    }
    out
}

fn finite_run(r: &TextRunInfo) -> bool {
    [r.size, r.kerning, r.tracking, r.baseline, r.opacity, r.r, r.g, r.b].iter().all(|v| v.is_finite())
        && (1.0..=4096.0).contains(&r.size)
        && (0.0..=1.0).contains(&r.opacity)
}

/// What a text layer keeps: every number in range, and its runs (when it keeps any) covering it.
fn check_kept(t: &TextInfo) -> Result<(), String> {
    let numbers = [t.size, t.kerning, t.tracking, t.leading, t.baseline, t.opacity, t.r, t.g, t.b, t.x, t.y, t.width];
    if !numbers.iter().all(|v| v.is_finite()) || !t.runs.iter().all(finite_run) {
        return Err(format!("a number out of range: {t:?}"));
    }
    let covered: u32 = t.runs.iter().map(|r| r.len).sum();
    if !t.runs.is_empty() && covered as usize != t.text.chars().count() {
        return Err(format!("runs cover {covered} of {}: {t:?}", t.text.chars().count()));
    }
    Ok(())
}

/// The calls an app makes for the text it shows (its box, carets, chosen letters, places
/// counted in UTF-16), on `info`: answers in range.
fn check_shown(rng: &mut Rng, info: &TextInfo) -> Result<(), String> {
    let b = crate::text_box(info.clone());
    if b.len() != 4 || !b.iter().all(|v| v.is_finite()) || b[2] < 0.0 || b[3] < 0.0 {
        return Err(format!("box {b:?}"));
    }
    let count = info.text.chars().count();
    let caret = crate::text_caret(info.clone(), rng.place(count));
    if !(caret.is_empty() || (caret.len() == 3 && caret.iter().all(|v| v.is_finite()))) {
        return Err(format!("caret {caret:?}"));
    }
    let (from, to) = (rng.place(count), rng.place(count));
    if let Some(p) = crate::draw_chosen_text(info.clone(), from, to, 0xFF00_76FD) {
        let pixels = u64::from(p.width) * u64::from(p.height);
        if p.width == 0 || p.height == 0 || p.rgba.len() as u64 != pixels * 4 || pixels > 4096 * 4096 {
            return Err(format!("chosen picture {}x{} with {} bytes", p.width, p.height, p.rgba.len()));
        }
    }
    let units = info.text.encode_utf16().count();
    let utf16 = rng.place(units);
    let index = crate::text_index_from_utf16(info.text.clone(), utf16);
    if index as usize > count {
        return Err(format!("UTF-16 place {utf16} as character {index} of {count}"));
    }
    let back = crate::text_index_to_utf16(info.text.clone(), index);
    if back as usize > units {
        return Err(format!("character {index} as UTF-16 place {back} of {units}"));
    }
    Ok(())
}

/// One step of an edit, as the app makes them: the step's name, for a failure's message.
fn step(rng: &mut Rng, s: &CanvasSession, id: &mut u64) -> Result<String, String> {
    let now = s.layer_text(*id).ok_or("the text layer went")?;
    let count = now.text.chars().count();
    let done = match rng.below(14) {
        // typing: a piece put in at the caret (or over the letters chosen), or some taken out,
        // then the caret where it lands, as the field tells it
        0..=3 => {
            let chars: Vec<char> = now.text.chars().collect();
            let (a, b) = (rng.below(count + 1), rng.below(count + 1));
            let (a, b) = (a.min(b), a.max(b));
            s.text_select(a as u32, b as u32);
            let typed = if rng.one_in(4) { String::new() } else { words(rng, 2) };
            let text: String =
                chars[..a].iter().copied().chain(typed.chars()).chain(chars[b..].iter().copied()).collect();
            let at = (a + typed.chars().count()) as u32;
            s.set_text(TextInfo { text, ..now }).ok_or("typing")?;
            s.text_select(at, at);
            "typed".to_owned()
        }
        4 => {
            let (a, b) = (rng.place(count), rng.place(count));
            s.text_select(a, b);
            format!("chose {a}..{b}")
        }
        5 | 6 => {
            let (a, b) = (rng.place(count), rng.place(count));
            let c = change(rng);
            let name = format!("restyled {a}..{b} {c:?}");
            s.text_restyle(a, b, c).ok_or("restyle")?;
            name
        }
        7 => {
            let (a, b) = (rng.place(count), rng.place(count));
            let look = s.text_look(a, b).ok_or("look")?;
            if !finite_run(&look) {
                return Err(format!("the look of {a}..{b} out of range: {look:?}"));
            }
            format!("looked at {a}..{b}")
        }
        8 => {
            let (x, y) = if rng.one_in(6) {
                (rng.pick(AWKWARD), rng.pick(AWKWARD))
            } else {
                (rng.below(500) as f32 - 50.0, rng.below(500) as f32 - 50.0)
            };
            let taps = rng.below(5) as u32;
            if let Some(chosen) = s.text_tap(x, y, taps)
                && (chosen.len() != 2 || chosen.iter().any(|&c| c as usize > count))
            {
                return Err(format!("taps chose {chosen:?} of {count}"));
            }
            format!("tapped {taps} at {x},{y}")
        }
        // the whole text's settings and box, its runs given whole as an app may give them
        9 => {
            let mut whole = base(rng);
            whole.text = now.text.clone();
            if rng.one_in(2) {
                whole.runs = runs(rng, &whole.text);
            }
            s.set_text(whole).ok_or("set")?;
            "set the whole text".to_owned()
        }
        10 => {
            let side = rng.pick(&[TextSide::Left, TextSide::Right]);
            let point = |rng: &mut Rng| if rng.one_in(8) { rng.pick(AWKWARD) } else { rng.below(600) as f32 - 100.0 };
            s.text_side_at(point(rng), point(rng), 20.0);
            s.text_side_begin(side, point(rng), point(rng));
            for _ in 0..rng.below(4) {
                s.text_side_drag(point(rng), point(rng));
            }
            s.text_side_end();
            if rng.one_in(2) {
                s.text_box_undo();
            } else {
                s.text_box_redo();
            }
            "dragged a side".to_owned()
        }
        11 => {
            s.set_color(rng.number(), rng.number(), rng.number());
            "chose a colour".to_owned()
        }
        12 => {
            if let Some(job) = s.text_draw_start() {
                s.text_draw_put(job.draw());
            }
            "drew it".to_owned()
        }
        // ended (kept or not) and, if it's still there, opened again
        _ => {
            s.text_end(rng.one_in(3));
            match s.layer_text(*id) {
                Some(kept) => s.text_begin(Some(*id), kept).ok_or("opened again")?,
                None => {
                    *id = s.text_begin(None, base(rng)).ok_or("new text")?;
                    *id
                }
            };
            "ended and began again".to_owned()
        }
    };
    let after = s.layer_text(*id).ok_or("the text layer went")?;
    check_kept(&after)?;
    check_shown(rng, &after)?;
    Ok(done)
}

/// The fonts text is drawn with in these tests: the bundled face, and the computer's own Chinese
/// one when it has one (each script then has letters to shape, besides the missing ones).
fn fonts() {
    crate::add_text_font(include_bytes!("../../../android/app/src/main/assets/fonts/Inter-Regular.ttf").to_vec());
    let chinese = [
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/simsun.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/System/Library/Fonts/PingFang.ttc",
    ];
    if let Some(bytes) = chinese.iter().find_map(|p| std::fs::read(p).ok()) {
        crate::add_text_font(bytes);
    }
}

#[test]
fn random_edits_and_styles_over_any_words_never_panic_and_stay_in_range() {
    fonts();
    let started = std::time::Instant::now();
    let mut steps = 0;
    // more for a longer search (4800 steps, 160 seeds, found nothing on 12-02)
    let seeds = std::env::var("PROCRAFT_TEXT_FUZZ_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(60u64);
    for seed in 1..=seeds {
        let mut rng = Rng::new(seed);
        let s = CanvasSession::new(400, 400);
        let mut id = s.text_begin(None, base(&mut rng)).expect("new text");
        let mut log: Vec<String> = Vec::new();
        for _ in 0..30 {
            let before = s.layer_text(id);
            match catch_unwind(AssertUnwindSafe(|| step(&mut rng, &s, &mut id))) {
                Ok(Ok(done)) => log.push(done),
                Ok(Err(e)) => panic!("seed {seed}, after {log:?}: {e}\n(the text was {before:?})"),
                Err(p) => panic!(
                    "seed {seed}, after {log:?}: panicked: {}\n(the text was {before:?})",
                    procraft_gpu::panic_message(p.as_ref())
                ),
            }
            steps += 1;
        }
        s.text_end(true);
    }
    eprintln!("{steps} steps in {:.1} s", started.elapsed().as_secs_f32());
}

/// Raw text an app put together itself (not yet kept by a layer, as new text being placed is):
/// laid out, measured and drawn with its numbers held in range, never a panic.
#[test]
fn text_an_app_makes_itself_is_measured_and_drawn_whatever_its_numbers() {
    fonts();
    for seed in 1..=300u64 {
        let mut rng = Rng::new(seed ^ 0xABCD);
        let mut info = base(&mut rng);
        if rng.one_in(2) {
            info.runs = runs(&mut rng, &info.text);
        }
        let shown = catch_unwind(AssertUnwindSafe(|| {
            check_shown(&mut rng, &info)?;
            let px = crate::draw_text(info.clone(), 64, 32);
            if px.len() != 64 * 32 * 4 {
                return Err(format!("{} bytes drawn", px.len()));
            }
            Ok(())
        }));
        match shown {
            Ok(Ok(())) => {}
            Ok(Err(e)) => panic!("seed {seed}: {e}\n{info:?}"),
            Err(p) => panic!("seed {seed}: panicked: {}\n{info:?}", procraft_gpu::panic_message(p.as_ref())),
        }
    }
}

/// The report's steps (#491): new text, typed over in Chinese (and in English), then each change
/// the style sheet makes, with the caret after the words and with all of them chosen.
#[test]
fn new_text_typed_over_in_chinese_takes_every_style_change() {
    fonts();
    for typed in ["你好", "Hi", "编辑样式😀", ""] {
        let s = CanvasSession::new(400, 400);
        let base =
            TextInfo { text: "Text".to_owned(), font: "sans-serif".to_owned(), style: "Medium".to_owned(), ..plain() };
        let id = s.text_begin(None, base).unwrap();
        // all of "Text" chosen as it begins: typing replaces it, the caret after what was typed
        let now = s.layer_text(id).unwrap();
        s.set_text(TextInfo { text: typed.to_owned(), ..now }).unwrap();
        let end = typed.chars().count() as u32;
        s.text_select(end, end);
        let changes = [
            TextStyleChange::Font { family: "serif".to_owned() },
            TextStyleChange::Style { name: "Bold".to_owned() },
            TextStyleChange::Style { name: "常规".to_owned() },
            TextStyleChange::Size { size: 200.0 },
            TextStyleChange::Kerning { value: 0.4 },
            TextStyleChange::Tracking { value: -0.3 },
            TextStyleChange::Baseline { value: 0.2 },
            TextStyleChange::Opacity { value: 0.5 },
            TextStyleChange::Underline { on: true },
            TextStyleChange::Outline { on: true },
            TextStyleChange::Colour { r: 1.0, g: 0.0, b: 0.0 },
        ];
        for c in changes {
            for (a, b) in [(end, end), (0, end)] {
                let t = s.text_restyle(a, b, c.clone()).unwrap_or_else(|| panic!("{typed:?} {c:?}"));
                check_kept(&t).unwrap();
                assert!(finite_run(&s.text_look(a, b).unwrap()), "{typed:?} {c:?}");
                check_shown(&mut Rng::new(u64::from(a + b)), &t).unwrap();
            }
        }
        s.text_end(true);
    }
}

/// Text of one ordinary look, 40 pixels, at (100, 50), as wide as its words.
fn plain() -> TextInfo {
    TextInfo {
        text: String::new(),
        font: "inter".to_owned(),
        style: "Regular".to_owned(),
        size: 40.0,
        kerning: 0.0,
        tracking: 0.0,
        leading: 0.0,
        baseline: 0.0,
        opacity: 1.0,
        align: TextAlignment::Center,
        underline: false,
        outline: false,
        vertical: false,
        all_caps: false,
        r: 0.0,
        g: 0.0,
        b: 0.0,
        x: 100.0,
        y: 50.0,
        width: 0.0,
        runs: Vec::new(),
    }
}

/// The styles come with their weights and slants, so an app finds the regular and medium ones
/// by those, not by names of its own (a build of the app with its words changed asked for a
/// "Regular" the list didn't have, and stopped).
#[test]
fn each_style_comes_with_its_weight_and_one_upright_style_is_regular_and_one_medium() {
    let faces = crate::text_style_faces();
    let names: Vec<String> = faces.iter().map(|f| f.name.clone()).collect();
    assert_eq!(names, crate::text_styles());
    let upright =
        |w: u16| faces.iter().filter(|f| f.weight == w && !f.italic).map(|f| f.name.as_str()).collect::<Vec<_>>();
    assert_eq!(upright(400), ["Regular"]);
    assert_eq!(upright(500), ["Medium"]);
    assert_eq!(upright(700), ["Bold"]);
    for f in &faces {
        assert_eq!(f.italic, f.name.ends_with("Italic"), "{f:?}");
        assert!((100..=900).contains(&f.weight), "{f:?}");
        // each slanting style beside its upright one, of the same weight
        if f.italic {
            assert!(faces.iter().any(|g| !g.italic && g.weight == f.weight), "{f:?}");
        }
    }
}
