//! A brush engine behind the door: its records written and read back, and its calls on a door copy
//! on each engine built in, capped.

use super::*;
use crate::doors::{Limits, MOST_CALLS_DEEP, Owner};
use crate::runtime::{Config, Engine as Runner, EngineKind, compiler_built_in};

fn engines() -> Vec<Runner> {
    let kinds = if compiler_built_in() {
        vec![EngineKind::Interpreter, EngineKind::Compiler]
    } else {
        vec![EngineKind::Interpreter]
    };
    kinds
        .into_iter()
        .map(|kind| {
            Runner::new(Config::default().consume_fuel(true).set_max_recursion_depth(MOST_CALLS_DEEP).engine(kind))
        })
        .collect()
}

fn tip(w: u32, h: u32, channels: usize) -> Vec<u8> {
    let mut r = Record::default();
    r.field(field::TIP_WIDTH, &w.to_le_bytes())
        .field(field::TIP_HEIGHT, &h.to_le_bytes())
        .field(field::TIP_PIXELS, &vec![200; (w * h) as usize * channels]);
    r.bytes()
}

fn made_record() -> Vec<u8> {
    let mut one = Record::default();
    one.field(field::MADE_NAME, "Ink".as_bytes())
        .field(field::MADE_DATA, b"settings")
        .field(field::MADE_THUMBNAIL, b"\x89PNG..");
    let mut two = Record::default();
    two.field(field::MADE_NAME, "No data".as_bytes());
    let mut three = Record::default();
    three
        .field(field::MADE_NAME, "Plain".as_bytes())
        .field(field::MADE_DATA, b"x")
        .field(field::MADE_THUMBNAIL, b"GIF89a");
    let mut r = Record::default();
    r.field(field::MADE, &one.bytes())
        .field(field::MADE, &two.bytes())
        .field(99, b"later")
        .field(field::MADE, &three.bytes());
    r.bytes()
}

fn look_record() -> Vec<u8> {
    let mut texture = Record::default();
    texture
        .field(field::TIP_WIDTH, &4_u32.to_le_bytes())
        .field(field::TIP_HEIGHT, &2_u32.to_le_bytes())
        .field(field::TIP_PIXELS, &[9; 8])
        .floats(field::TEXTURE_SCALE, &[2.0])
        .field(field::TEXTURE_MODE, &35_u32.to_le_bytes());
    let mut second = Record::default();
    second.field(field::TIP, &tip(3, 3, 1)).field(field::SECOND_COMBINE, &27_u32.to_le_bytes());
    let mut r = Record::default();
    r.field(field::TIP, &tip(8, 4, 1))
        .field(field::TIP, &tip(2, 2, 1))
        .field(field::BUILD, &[1])
        .field(field::BLEND, &1_u32.to_le_bytes())
        .field(field::TEXTURE, &texture.bytes())
        .field(field::SECOND, &second.bytes())
        .floats(field::AIRBRUSH, &[1.0])
        .field(field::UNDER_START, &9000_u32.to_le_bytes())
        .field(field::STORE, &[1]);
    r.bytes()
}

fn dab(x: f32, flags: u32) -> [u8; DAB_BYTES] {
    let mut words = [0_u32; 24];
    words[0] = x.to_bits();
    words[1] = 2.5_f32.to_bits();
    words[2] = 10.0_f32.to_bits();
    words[7] = 1;
    words[8] = flags;
    let mut bytes = [0_u8; DAB_BYTES];
    for (i, w) in words.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    bytes
}

/// `bytes` as a string in the text format.
fn data(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

/// A brush engine under `family`'s names: an import answers [`made_record`], a load the look (or
/// -1 for data starting with `x`), a begin stroke 3 (or -1 if handed nothing), each add two dabs,
/// an end one; `brush_under` keeps the length it was handed at 3000.
fn module(family: &str) -> Vec<u8> {
    let made = made_record();
    let look = look_record();
    let mut dabs = dab(1.0, flag::OWN_COLOUR).to_vec();
    dabs.extend_from_slice(&dab(2.0, flag::TELLS_UNDER));
    let (made_at, look_at, dabs_at) = (8192, 8192 + 4096, 8192 + 8192);
    wat::parse_str(format!(
        r#"(module
            (import "{family}@1" "log" (func $log (param i32 i32 i32)))
            (memory (export "memory") 1)
            (global $out (mut i32) (i32.const 0))
            (data (i32.const {made_at}) "{made}")
            (data (i32.const {look_at}) "{look}")
            (data (i32.const {dabs_at}) "{dabs}")
            (func (export "{family}_alloc") (param i32) (result i32) (i32.const 1024))
            (func (export "{family}_start") (result i32) (i32.const 0))
            (func (export "{family}_message") (param i32 i32) (result i32) (i32.const 0))
            (func (export "{family}_brush_in") (param i32) (result i32) (i32.const 1024))
            (func (export "{family}_brush_out") (result i32) (global.get $out))
            (func (export "{family}_brush_import") (param i32 i32) (result i32)
                (global.set $out (i32.const {made_at})) (i32.const {made_len}))
            (func (export "{family}_brush_load") (param i32 i32) (result i32)
                ;; field 2 (the data) starts at 1024 + 6 + 8 (the id) + 6
                (if (result i32) (i32.eq (i32.load8_u (i32.const 1044)) (i32.const 120))
                    (then (i32.const -1))
                    (else (global.set $out (i32.const {look_at})) (i32.const {look_len}))))
            (func (export "{family}_brush_begin") (param i32) (result i32)
                (if (result i32) (i32.eqz (local.get 0)) (then (i32.const -1)) (else (i32.const 3))))
            (func (export "{family}_brush_add") (param i32 i32) (result i32)
                (global.set $out (i32.const {dabs_at})) (i32.const 2))
            (func (export "{family}_brush_end") (param i32) (result i32)
                (global.set $out (i32.const {dabs_at})) (i32.const 1))
            (func (export "{family}_brush_under") (param i32 i32) (result i32)
                (i32.store (i32.const 3000) (local.get 1)) (i32.const 0)))"#,
        made = data(&made),
        made_len = made.len(),
        look = data(&look),
        look_len = look.len(),
        dabs = data(&dabs),
    ))
    .unwrap()
}

#[test]
fn an_engine_behind_the_door_makes_loads_and_draws_alike_on_each_engine() {
    for engine in engines() {
        let kind = engine.kind();
        for family in ["craft", "tooncraft", "procraft"] {
            let mut copy = DoorCopy::start_on(
                &engine,
                &module(family),
                Owner::new("jane.pens"),
                Limits { memory: 1 << 20, ..Limits::default() },
                &[],
            )
            .unwrap();
            let calls = BrushCalls::of(&mut copy).unwrap_or_else(|| panic!("{family} on {kind:?}"));
            let answer = calls
                .import(&mut copy, 0, &file_record("pens.brush", b"bytes"), (IMPORT_FUEL, MOST_IMPORT_TIME))
                .unwrap();
            let made = read_made(&answer);
            assert_eq!(made.len(), 2, "a brush with no data isn't one");
            assert_eq!(
                made[0],
                Made { name: "Ink".into(), data: b"settings".to_vec(), thumbnail: Some(b"\x89PNG..".to_vec()) }
            );
            assert_eq!(made[1].thumbnail, None, "a preview only as a PNG");
            let look = calls.load(&mut copy, 0, &load_record(7, b"settings", false)).unwrap().unwrap();
            assert_eq!(look, look_record());
            assert_eq!(calls.load(&mut copy, 0, &load_record(7, b"xyz", false)).unwrap(), None, "refused");
            assert_eq!(calls.begin(&mut copy, &[]).unwrap(), None, "load it first");
            let stroke = calls.begin(&mut copy, &Begin { brush: 7, ..Begin::default() }.record()).unwrap().unwrap();
            assert_eq!(stroke, 3);
            let samples = samples_record(&[Sample { x: 1.0, y: 2.0, pressure: 0.5, ..Sample::default() }; 4]);
            assert_eq!(samples.len(), 4 * SAMPLE_BYTES);
            let dabs = calls.add(&mut copy, stroke, &samples).unwrap();
            assert_eq!(dabs.len(), 2);
            assert_eq!((dabs[0].x(), dabs[0].y(), dabs[0].diameter(), dabs[0].tip()), (1.0, 2.5, 10.0, 1));
            assert!(!dabs[0].asks_under() && dabs[1].asks_under());
            calls.under(&mut copy, stroke, &[0; 16]).unwrap();
            assert_eq!(copy.read(3000, 4), Some(16_i32.to_le_bytes().to_vec()));
            assert_eq!(calls.end(&mut copy, stroke).unwrap().len(), 1);
        }
    }
}

#[test]
fn a_look_reads_back_as_its_engine_gave_it() {
    let look = read_look(&look_record()).unwrap();
    assert_eq!((look.tip_kind, look.tips.len(), look.build, look.blend), (TipKind::Mask, 2, Build::Towards, Some(1)));
    assert_eq!(look.tips[0], Tip { width: 8, height: 4, pixels: vec![200; 32] });
    let texture = look.texture.unwrap();
    assert_eq!((texture.tip.width, texture.scale, texture.mode), (4, 2.0, 35));
    let second = look.second.unwrap();
    assert_eq!((second.tips.len(), second.build, second.combine), (1, Build::Towards, 27));
    // the pen at most every 4 ms; the colours under at most 512 a side; a store only for a smudge
    assert_eq!((look.airbrush, look.under_start, look.store), (Some(MOST_AIRBRUSH_MS), MOST_UNDER_START, 0));
    // a tip of the wrong size, or none: no look
    let mut wrong = Record::default();
    wrong.field(field::TIP, &tip(2, 2, 1)[..20]);
    assert!(read_look(&wrong.bytes()).is_none());
    assert!(read_look(&[]).is_none());
    // pictures take four bytes a pixel
    let mut pictures = Record::default();
    pictures
        .field(field::TIP_KIND, &[1])
        .field(field::TIP, &tip(2, 2, 4))
        .field(field::SMUDGES, &[1])
        .field(field::STORE, &[1]);
    let look = read_look(&pictures.bytes()).unwrap();
    assert_eq!((look.tip_kind, look.smudges, look.store), (TipKind::Picture, true, 1));
    // a texture out of its scales is left out, the look kept
    let mut texture = Record::default();
    texture
        .field(field::TIP_WIDTH, &1_u32.to_le_bytes())
        .field(field::TIP_HEIGHT, &1_u32.to_le_bytes())
        .field(field::TIP_PIXELS, &[1])
        .floats(field::TEXTURE_SCALE, &[5000.0]);
    let mut r = Record::default();
    r.field(field::TIP, &tip(1, 1, 1)).field(field::TEXTURE, &texture.bytes());
    assert_eq!(read_look(&r.bytes()).map(|l| l.texture), Some(None));
}

#[test]
fn a_look_s_build_modes_fixed_texture_and_opacity_range_read_back() {
    // builds 2 and 3, and one an older engine doesn't know as over
    for (byte, build) in
        [(0, Build::Over), (1, Build::Towards), (2, Build::Strongest), (3, Build::Gradual), (9, Build::Over)]
    {
        let mut r = Record::default();
        r.field(field::TIP, &tip(1, 1, 1)).field(field::BUILD, &[byte]);
        assert_eq!(read_look(&r.bytes()).map(|l| l.build), Some(build));
    }
    // a texture fixed to the canvas at its strength (held to 0..1), turned
    let mut texture = Record::default();
    texture
        .field(field::TIP_WIDTH, &1_u32.to_le_bytes())
        .field(field::TIP_HEIGHT, &1_u32.to_le_bytes())
        .field(field::TIP_PIXELS, &[1])
        .floats(field::TEXTURE_FIXED, &[1.5])
        .floats(field::TEXTURE_TURN, &[0.5]);
    let mut r = Record::default();
    r.field(field::TIP, &tip(1, 1, 1))
        .field(field::TEXTURE, &texture.bytes())
        .floats(field::OPACITY_RANGE, &[0.25, 0.75]);
    let look = read_look(&r.bytes()).unwrap();
    let t = look.texture.unwrap();
    assert_eq!((t.fixed, t.turn, look.opacity), (Some(1.0), 0.5, [0.25, 0.75]));
    // read by each dab, unturned, the opacity from 0 to 1, unless it says; a range that doesn't
    // hold up is left out
    let look = read_look(&look_record()).unwrap();
    assert_eq!((look.texture.unwrap().fixed, look.opacity), (None, [0.0, 1.0]));
    for range in [[0.8, 0.2], [-0.1, 1.0], [0.0, 1.5]] {
        let mut r = Record::default();
        r.field(field::TIP, &tip(1, 1, 1)).floats(field::OPACITY_RANGE, &range);
        assert_eq!(read_look(&r.bytes()).map(|l| l.opacity), Some([0.0, 1.0]), "{range:?}");
    }
}

#[test]
fn engines_are_checked_as_declared_and_files_go_to_those_that_read_them() {
    let engine = |key: &str, accepts: &[&str]| Engine {
        key: key.into(),
        label: "Pens".into(),
        accepts: accepts.iter().map(|a| (*a).to_owned()).collect(),
        studio: None,
    };
    let fit = |engines: &[Engine]| engines_fit(engines, |k| !k.is_empty(), |l| !l.is_empty(), &["studio"]);
    assert!(fit(&[engine("pens", &["brush", "brushset"]), engine("krita", &["kpp"])]));
    assert!(!fit(&[engine("pens", &["brush"]), engine("pens", &["kpp"])]), "keys of their own");
    assert!(
        !fit(&[engine("pens", &[])])
            && !fit(&[engine("pens", &["Brush"])])
            && !fit(&[engine("pens", &["brush", "brush"])])
    );
    let five: Vec<Engine> = (0..5).map(|i| Engine { key: format!("k{i}"), ..engine("a", &["a"]) }).collect();
    assert!(!fit(&five), "at most four engines");
    let mut studio = engine("pens", &["brush"]);
    studio.studio = Some("studio".into());
    assert!(fit(std::slice::from_ref(&studio)));
    studio.studio = Some("other".into());
    assert!(!fit(&[studio]));
    // endings up to sixteen characters long: a brush library's twelve, not seventeen
    assert!(fit(&[engine("pens", &["brush", "brushset", "brushlibrary"])]));
    assert!(fit(&[engine("pens", &["abcdefghijklmnop"])]) && !fit(&[engine("pens", &["abcdefghijklmnopq"])]));
    assert!(ending("brushlibrary") && !ending("") && !ending("brush.set") && !ending("brush-set"));
    let engines = [engine("pens", &["brush", "brushset", "brushlibrary"]), engine("krita", &["kpp", "bundle"])];
    let reading = |name: &str| engines_for(&engines, name).map(|(i, _)| i).collect::<Vec<_>>();
    assert_eq!(reading("Set.BRUSHSET"), [0]);
    assert_eq!(reading("Mine.brushlibrary"), [0]);
    assert_eq!(reading("a.kpp"), [1]);
    assert_eq!(reading("a.abr"), Vec::<usize>::new());
    assert_eq!(reading(""), [0, 1], "a file with no name goes to every engine");
}

#[test]
fn a_stroke_s_start_and_samples_are_handed_as_records() {
    let begin = Begin {
        brush: 9,
        colour: [1.0, 0.5, 0.0],
        tool: 2,
        under: Some((-1, 2, 1, vec![1, 2, 3, 4])),
        ..Begin::default()
    };
    let record = begin.record();
    assert_eq!(crate::records::field(&record, field::BEGIN_BRUSH).and_then(crate::records::u64_of), Some(9));
    assert_eq!(crate::records::field(&record, field::BEGIN_TOOL), Some(&[2][..]));
    let under = crate::records::field(&record, field::BEGIN_UNDER).unwrap();
    assert_eq!(under.len(), 16);
    assert_eq!(&under[12..], &[1, 2, 3, 4]);
    let sample = Sample { x: 1.0, time_ms: 2.5, ..Sample::default() };
    let bytes = samples_record(&[sample]);
    assert_eq!(&bytes[24..], &2.5_f64.to_le_bytes());
    assert_eq!(read_dabs(&[0; DAB_BYTES * 2 + 5]).len(), 2);
}

#[test]
fn the_look_s_numbers_have_names_of_their_own() {
    // the softly taken rules start where the rules end
    assert_eq!(texture::MULTIPLY + texture::SOFT, 48);
    assert_eq!((texture::WEIGHED_LINEAR_HEIGHT, texture::LIGHTNESS, texture::GRADIENT), (45, 46, 47));
    assert_eq!((blend::HEIGHT, blend::LINEAR_HEIGHT, blend::BEHIND), (27, 28, 29));
}
