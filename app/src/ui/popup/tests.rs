//! The popup, laid out headlessly with the real fonts. The main rule checked everywhere:
//! nothing visible is painted outside the card, whatever the text.

use gpui::{Pixels, TestApp, TestAppWindow, point, size};
use kishi_agent::models::ProviderModels;
use kishi_agent::providers::ModelInfo;
use kishi_agent::{AgentEvent, DoneReason, ProjectContext, ProjectHow};

use super::*;
use crate::agent_bridge;
use crate::config::Config;
use crate::platform::{Monitor, WindowInfo};
use crate::ui::settings::{ProviderInfo, Settings};
use crate::ui::test_support::{Painted, app};

const BROWSER: &str = "google-chrome";
const TERMINAL: &str = "com.mitchellh.ghostty";

fn unbroken() -> String {
    "abcdefghij".repeat(25)
}

fn many_long_lines() -> String {
    (1..=8).map(|i| format!("line {i}: {}", unbroken())).collect::<Vec<_>>().join("\n")
}

fn fixture(name: &str) -> String {
    let path = format!("{}/../tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    json["turns"][0]["text"].as_str().unwrap().to_string()
}

fn capture(selection: Option<&str>, class: &str) -> Capture {
    Capture {
        selection: selection.map(Into::into),
        window: Some(WindowInfo { class: class.into(), title: "test".into(), pid: 0, address: "0x1".into() }),
        pointer: (500., 150.),
        monitor: Monitor::default(),
        project: None,
    }
}

struct Opened {
    _app: TestApp,
    w: TestAppWindow<Popup>,
}

/// Open the popup the way `open` does: on Linux a window at the first-guess height that
/// follows the card; elsewhere a window at the card's max height that never resizes.
fn open(capture: Capture) -> Opened {
    let mut app = app();
    app.update(|cx| agent_bridge::start(cx, &Config::default()));
    let placement = place(&capture);
    let class = capture.window.as_ref().map(|w| w.class.clone()).unwrap_or_default();
    let guess = initial_height(capture.selection.as_deref().map(|s| Quote::new(s, &class)).as_ref());
    let height = if cfg!(target_os = "linux") { guess } else { placement.max_height };
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(CARD_WIDTH + 2. * SHADOW_PAD), px(height + 2. * SHADOW_PAD)));
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
    let w = app.open_window_with_options(options, |window, cx| Popup::new(capture, placement, window, cx));
    let handle = w.handle();
    app.update_global::<AppState, _>(|s, _| s.popup = Some(handle));
    Opened { _app: app, w }
}

/// Play an answer into the thread as the agent would send it.
fn answer(w: &mut TestAppWindow<Popup>, question: &str, text: &str, replacement: Option<&str>) {
    w.update(|p, window, cx| {
        p.thread.start(question);
        let session = p.thread.session;
        for chunk in text.as_bytes().chunks(40).map(|c| String::from_utf8_lossy(c).into_owned()) {
            p.on_agent_event(AgentEvent::Delta { session, text: chunk }, window, cx);
        }
        if let Some(r) = replacement {
            p.on_agent_event(AgentEvent::Replacement { session, text: r.into() }, window, cx);
        }
        p.on_agent_event(AgentEvent::Done { session, reason: DoneReason::Completed }, window, cx);
    });
}

struct Frame {
    painted: Painted,
    card: Bounds<Pixels>,
    window: Size<Pixels>,
    viewport: Size<Pixels>,
    max_height: f32,
}

/// Draw until the window has followed the card (the resize waits for the next frame). The
/// test window only records a resize; deliver it the way a compositor would, so the next
/// frame is laid out and clipped at the new size.
fn settle(w: &mut TestAppWindow<Popup>) -> Frame {
    for _ in 0..6 {
        w.draw();
        // (`TestAppWindow::simulate_resize` can't: it holds the app while the window's
        // resize handler needs it, and the handler's error is only logged.)
        w.update(|_, window, cx| {
            window.simulate_next_frame(cx);
            if window.bounds().size != window.viewport_size() {
                window.bounds_changed(cx);
            }
        });
    }
    w.draw();
    w.update(|p, window, _| Frame {
        painted: Painted::of(window),
        card: p.card,
        window: window.bounds().size,
        viewport: window.viewport_size(),
        max_height: p.placement.max_height,
    })
}

fn assert_contained(f: &Frame, what: &str) {
    assert_eq!(f.window, f.viewport, "{what}: the frame was drawn at the window's real size");
    // `card` is the area inside the card's 1 px border; the border is part of the card.
    let out = f.painted.outside(f.card.dilate(px(1.)));
    assert!(out.is_empty(), "{what}: {} things painted outside the card {:?}, e.g. {:?}", out.len(), f.card, &out[..out.len().min(3)]);
    assert!(!f.painted.glyphs.is_empty(), "{what}: something is drawn");
    assert!(f.card.size.height + px(2.) <= px(f.max_height + 0.5), "{what}: card {:?} is taller than allowed ({})", f.card.size.height, f.max_height);
    assert!(f.card.bottom() <= f.window.height + px(0.5), "{what}: the card runs past the window's bottom");
    #[cfg(target_os = "linux")]
    {
        let want = f.card.size.height + px(2. * SHADOW_PAD);
        assert!((f.window.height - want).abs() < px(0.5), "{what}: window {:?} doesn't fit the card ({want:?})", f.window.height);
    }
}

#[test]
fn quotes_stay_inside_the_card_and_take_at_most_three_lines() {
    let cases = [
        ("short prose", "let task = args[2];", BROWSER),
        ("short code", "let task = args[2];", TERMINAL),
        ("unbroken prose", &unbroken() as &str, BROWSER),
        ("unbroken code", &unbroken(), TERMINAL),
        ("many long prose lines", &many_long_lines(), BROWSER),
        ("many long code lines", &many_long_lines(), TERMINAL),
    ];
    for (what, selection, class) in cases {
        let mut o = open(capture(Some(selection), class));
        let f = settle(&mut o.w);
        assert_contained(&f, what);
        assert!(f.painted.cut_glyphs.is_empty(), "{what}: letters cut off: {:?}", &f.painted.cut_glyphs[..f.painted.cut_glyphs.len().min(3)]);
        let three_lines = if class == BROWSER { "x".repeat(62 * 3) } else { "x\nx\nx".into() };
        let limit = initial_height(Some(&Quote { text: three_lines, prose: class == BROWSER }));
        assert!(f32::from(f.card.size.height) <= limit + 3., "{what}: the quote is clamped to three lines");
    }
}

#[test]
fn the_first_guess_is_the_card_height_for_a_fresh_popup() {
    // A wrong guess means the popup opens at one size and jumps to another.
    let cases = [
        ("no selection", None, BROWSER),
        ("short code", Some("let task = args[2];".to_string()), TERMINAL),
        ("two code lines", Some("let a = 1;\nlet b = 2;".to_string()), TERMINAL),
        ("unbroken code", Some(unbroken()), TERMINAL),
        ("many long code lines", Some(many_long_lines()), TERMINAL),
        ("short prose", Some("Ownership rules".to_string()), BROWSER),
        ("long prose", Some("word ".repeat(60)), BROWSER),
    ];
    for (what, selection, class) in cases {
        let c = capture(selection.as_deref(), class);
        let guess = initial_height(c.selection.as_deref().map(|s| Quote::new(s, class)).as_ref());
        let mut o = open(c);
        let f = settle(&mut o.w);
        let measured = f32::from(f.card.size.height);
        assert!((guess - measured).abs() <= 3., "{what}: guessed {guess}, laid out {measured}");
    }
}

#[test]
fn long_questions_and_answers_wrap_inside_the_card() {
    let mut o = open(capture(Some("let task = args[2];"), BROWSER));
    answer(&mut o.w, &unbroken(), &fixture("long-lines.json"), Some("let task = args[2].clone();"));
    let f = settle(&mut o.w);
    assert_contained(&f, "long question, URL, inline code and code line, with the Replace footer");
}

#[test]
fn a_long_answer_stops_at_the_max_height_and_scrolls() {
    let mut o = open(capture(Some("let task = args[2];"), BROWSER));
    answer(&mut o.w, "", &fixture("long.json"), None);
    let f = settle(&mut o.w);
    assert_contained(&f, "long answer");
    let outer = f32::from(f.card.size.height) + 2.;
    assert!((outer - f.max_height).abs() < 0.5, "the card is at its max height: {outer} vs {}", f.max_height);
}

#[test]
fn above_the_pointer_the_card_grows_upward_inside_the_window() {
    let mut c = capture(Some("let task = args[2];"), TERMINAL);
    c.pointer = (500., 1040.);
    let mut o = open(c);
    assert!(o.w.read(|p, _| p.placement.above), "flipped near the bottom edge");
    answer(&mut o.w, "", &fixture("explain.json"), None);
    let f = settle(&mut o.w);
    assert_contained(&f, "flipped");
}

#[test]
fn a_long_project_name_doesnt_squeeze_the_input() {
    let mut c = capture(Some("let task = args[2];"), TERMINAL);
    c.project = Some(ProjectContext {
        root: "/tmp/a-project-folder-with-a-really-long-name-to-test-the-label-beside-the-input".into(),
        file: None,
        line: None,
        how: ProjectHow::Process,
    });
    let mut o = open(c);
    o.w.simulate_input(&unbroken());
    let f = settle(&mut o.w);
    assert_contained(&f, "long project name");
    let input_w = o.w.read(|p, cx| p.input.read(cx).drawn_bounds().unwrap().size.width);
    assert!(input_w > px(200.), "the input keeps most of the row, got {input_w:?}");
}

fn provider(id: &str, name: &str) -> ProviderInfo {
    ProviderInfo {
        id: id.into(),
        name: name.into(),
        credentialed: true,
        key_source: None,
        chatgpt: false,
        custom: true,
        local: false,
        efforts: vec!["low".into(), "high".into()],
        env_var: None,
    }
}

const LONG_ID: &str = "meta-llama/llama-4-maverick-17b-128e-instruct-with-an-extra-long-suffix-v2";
const LONG_PROVIDER: &str = "a-provider-with-a-really-long-name-for-testing";

fn long_settings(setup: bool) -> Settings {
    let config = Config { model: Some(format!("{LONG_PROVIDER}/{LONG_ID}")), effort: Some("high".into()), ..Default::default() };
    let models =
        [LONG_ID, "short"].iter().map(|m| ModelInfo { provider: LONG_PROVIDER.into(), id: m.to_string(), name: None, efforts: None }).collect();
    Settings::new(
        setup,
        vec![provider(LONG_PROVIDER, "A provider with a really long name for testing overflow in the settings list")],
        vec![ProviderModels { provider: LONG_PROVIDER.into(), name: "A provider with a really long name".into(), models, error: None }],
        config,
    )
}

#[test]
fn settings_and_the_setup_card_keep_long_names_inside() {
    for setup in [false, true] {
        let mut o = open(capture(Some("let task = args[2];"), BROWSER));
        o.w.update(|p, _, cx| {
            p.settings = Some(long_settings(setup));
            cx.notify();
        });
        let f = settle(&mut o.w);
        assert_contained(&f, if setup { "setup card" } else { "settings list" });
        assert!(f.painted.cut_glyphs.is_empty(), "letters cut off in settings: {:?}", &f.painted.cut_glyphs[..f.painted.cut_glyphs.len().min(3)]);
    }
}

#[test]
fn an_unbroken_error_line_wraps_inside() {
    let mut o = open(capture(Some("let task = args[2];"), BROWSER));
    o.w.update(|p, window, cx| {
        p.thread.start("");
        let session = p.thread.session;
        p.on_agent_event(AgentEvent::Error { session, message: format!("HTTP 400: {}", unbroken()) }, window, cx);
    });
    let f = settle(&mut o.w);
    assert_contained(&f, "error line");
}

#[test]
fn typing_a_long_question_keeps_it_inside() {
    let mut o = open(capture(Some("let task = args[2];"), BROWSER));
    o.w.simulate_input(&unbroken());
    let f = settle(&mut o.w);
    assert_contained(&f, "typed question");
}

#[test]
fn first_guess_counts_wrapped_code_lines() {
    let code = |text: &str| Quote { text: text.into(), prose: false };
    let one = initial_height(Some(&code("let x = 1;")));
    let wrapped = initial_height(Some(&code(&"a".repeat(150))));
    assert!((wrapped - one - 2. * CODE_LINE).abs() < 0.01, "150 characters wrap to 3 lines");
    let many = initial_height(Some(&code(&format!("{}\n{}", "a".repeat(300), "b".repeat(300)))));
    assert!((many - wrapped).abs() < 0.01, "never more than the clamp");
}

/// Wait for the real agent (on its own thread) to finish the current answer.
fn wait_for_answer(w: &mut TestAppWindow<Popup>) {
    for _ in 0..500 {
        // Runs the app's tasks, including the one forwarding agent events.
        w.update(|_, _, _| {});
        w.draw();
        if w.read(|p, _| !p.thread.busy()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let state = w.read(|p, _| format!("{:?}", p.thread.exchanges));
    panic!("the answer never finished: {state}");
}

#[test]
fn enter_explains_then_a_follow_up_proposes_a_replacement() {
    let mut o = open(capture(Some("let task = args[2];"), TERMINAL));
    let script = format!("{}/../tests/fixtures/flow.json", env!("CARGO_MANIFEST_DIR"));
    o.w.update(|_, _, cx| cx.global::<AppState>().registry.set_script(Some(script.into())));

    o.w.simulate_keystrokes("enter");
    wait_for_answer(&mut o.w);
    let (answers, question, replacement) =
        o.w.read(|p, _| (p.thread.exchanges.len(), p.thread.exchanges[0].question.clone(), p.thread.replacement.clone()));
    assert_eq!(answers, 1);
    assert_eq!(question, "", "Enter with nothing typed explains");
    assert!(o.w.read(|p, _| p.thread.exchanges[0].answer.contains("args[2]")), "the scripted answer arrived");
    assert_eq!(replacement, None, "an explanation proposes no fix");
    assert_contained(&settle(&mut o.w), "after the explanation");

    o.w.simulate_input("how do I fix it?");
    o.w.simulate_keystrokes("enter");
    wait_for_answer(&mut o.w);
    let (answers, question, replacement) =
        o.w.read(|p, _| (p.thread.exchanges.len(), p.thread.exchanges[1].question.clone(), p.thread.replacement.clone()));
    assert_eq!(answers, 2, "the follow-up joined the same thread");
    assert_eq!(question, "how do I fix it?");
    assert!(replacement.is_some(), "the fix is offered for Replace");
    assert!(o.w.read(|p, cx| p.input.read(cx).text().is_empty()), "the input cleared for the next question");
    assert_contained(&settle(&mut o.w), "with the Replace footer");
}
