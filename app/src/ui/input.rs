//! A single-line text input, adapted from GPUI's input example: cursor, selection,
//! clipboard, IME (through `EntityInputHandler`), and a masked mode for API keys.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels,
    Point, ShapedLine, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative,
    size,
};
use unicode_segmentation::UnicodeSegmentation;

use super::theme::*;

actions!(kishi_input, [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, Home, End, Paste, Cut, Copy, DeleteWordLeft]);

pub const CONTEXT: &str = "KishiInput";

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("ctrl-a", SelectAll, c),
        KeyBinding::new("ctrl-v", Paste, c),
        KeyBinding::new("ctrl-c", Copy, c),
        KeyBinding::new("ctrl-x", Cut, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
    ]);
}

/// What the input reports to the popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Changed,
    Left,
    Right,
    /// Backspace with nothing typed.
    BackspaceEmpty,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    /// How far the text is scrolled left so the cursor stays inside the input.
    scroll_x: Pixels,
    is_selecting: bool,
    /// Show dots instead of the text (API keys).
    pub masked: bool,
    /// Left/Right are reported as events instead of moving the cursor.
    pub list_mode: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl TextInput {
    pub fn new(cx: &mut Context<Self>, placeholder: impl Into<SharedString>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
            masked: false,
            list_mode: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.content
    }

    pub fn set_placeholder(&mut self, p: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = p.into();
        cx.notify();
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.content = text.to_string().into();
        self.selected_range = text.len()..text.len();
        self.selection_reversed = false;
        self.marked_range = None;
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.set_text("", cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.list_mode {
            return cx.emit(InputEvent::Left);
        }
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.list_mode {
            return cx.emit(InputEvent::Right);
        }
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.content.is_empty() {
            cx.emit(InputEvent::BackspaceEmpty);
            return;
        }
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let cursor = self.cursor_offset();
            let before = &self.content[..cursor];
            let trimmed = before.trim_end();
            let start = trimmed.rfind(char::is_whitespace).map(|i| i + 1).unwrap_or(0);
            self.select_to(start, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = true;
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        crate::debug!(
            "paste: clipboard {}",
            match &item {
                None => "has nothing kishi can read".to_string(),
                Some(i) => i.text().map_or("has no text".to_string(), |t| format!("has {} chars", t.chars().count())),
            }
        );
        if let Some(text) = item.and_then(|item| item.text()) {
            self.insert_pasted(&text, window, cx);
        }
    }

    /// Middle click pastes the primary selection, as elsewhere on Linux. Other systems
    /// have no primary selection.
    fn paste_primary(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "linux")]
        if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
            self.move_to(self.index_for_mouse_position(event.position), window, cx);
            self.insert_pasted(&text, window, cx);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (event, window, cx);
    }

    fn insert_pasted(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, text.trim_end_matches('\n').replace('\n', " ").as_str(), window, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(self.content[self.selected_range.clone()].to_string()));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed { self.selected_range.start } else { self.selected_range.end }
    }

    /// Where the input was last drawn (for tests).
    #[cfg(test)]
    pub fn drawn_bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
    }

    /// What is drawn: the text, or one dot per character when masked.
    fn display(&self) -> SharedString {
        if self.masked { "•".repeat(self.content.chars().count()).into() } else { self.content.clone() }
    }

    /// Map an offset in the content to the drawn text (they differ when masked).
    fn display_offset(&self, offset: usize) -> usize {
        if self.masked { self.content[..offset].chars().count() * '•'.len_utf8() } else { offset }
    }

    fn content_offset(&self, display_offset: usize) -> usize {
        if !self.masked {
            return display_offset;
        }
        let n = display_offset / '•'.len_utf8();
        self.content.char_indices().nth(n).map(|(i, _)| i).unwrap_or(self.content.len())
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref()) else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        self.content_offset(line.closest_index_for_x(position.x - bounds.left() + self.scroll_x))
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).rev().find_map(|(idx, _)| (idx < offset).then_some(idx)).unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content.grapheme_indices(true).find_map(|(idx, _)| (idx > offset).then_some(idx)).unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(&mut self, _ignore_disabled_input: bool, _window: &mut Window, _cx: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected_range), reversed: self.selection_reversed })
    }

    fn set_selected_text_range(&mut self, range_utf16: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range_utf16: Option<Range<usize>>, new_text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked_range.clone()).unwrap_or(self.selected_range.clone());
        self.content = (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16.as_ref().map(|r| self.range_from_utf16(r)).or(self.marked_range.clone()).unwrap_or(self.selected_range.clone());
        self.content = (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..]).into();
        self.marked_range = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (start, end) = (self.display_offset(range.start), self.display_offset(range.end));
        Some(Bounds::from_corners(
            point(bounds.left() - self.scroll_x + last_layout.x_for_index(start), bounds.top()),
            point(bounds.left() - self.scroll_x + last_layout.x_for_index(end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(&mut self, point: Point<Pixels>, _window: &mut Window, _cx: &mut Context<Self>) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        let utf8_index = self.content_offset(last_layout.closest_index_for_x(line_point.x + self.scroll_x));
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

const CURSOR_W: Pixels = px(1.5);

/// The scroll offset that keeps the cursor in view: unchanged while the cursor is visible,
/// otherwise the least movement that shows it, and never past the end of the text.
fn scroll_for_cursor(scroll: Pixels, cursor_x: Pixels, text_w: Pixels, view_w: Pixels) -> Pixels {
    let mut s = scroll;
    if cursor_x + CURSOR_W > s + view_w {
        s = cursor_x + CURSOR_W - view_w;
    }
    if cursor_x < s {
        s = cursor_x;
    }
    s.min((text_w + CURSOR_W - view_w).max(px(0.))).max(px(0.))
}

struct PrepaintState {
    scroll_x: Pixels,
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let selected_range = input.display_offset(input.selected_range.start)..input.display_offset(input.selected_range.end);
        let cursor = input.display_offset(input.cursor_offset());
        let style = window.text_style();
        let (display_text, text_color) =
            if input.content.is_empty() { (input.placeholder.clone(), text_3().into()) } else { (input.display(), style.color) };
        let run =
            TextRun { len: display_text.len(), font: style.font(), color: text_color, background_color: None, underline: None, strikethrough: None };
        let runs = match input.marked_range.as_ref().filter(|_| !input.masked && !input.content.is_empty()) {
            Some(marked) => vec![
                TextRun { len: marked.start, ..run.clone() },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle { color: Some(run.color), thickness: px(1.0), wavy: false }),
                    ..run.clone()
                },
                TextRun { len: display_text.len() - marked.end, ..run },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window.text_system().shape_line(display_text, font_size, &runs, None);
        let cursor_x = if input.content.is_empty() { px(0.) } else { line.x_for_index(cursor) };
        let scroll_x = if input.content.is_empty() { px(0.) } else { scroll_for_cursor(input.scroll_x, cursor_x, line.width, bounds.size.width) };
        let left = bounds.left() - scroll_x;
        let text_h = font_size * 1.25;
        let top = bounds.top() + (bounds.size.height - text_h) / 2.;
        let (selection, cursor) = if selected_range.is_empty() {
            (None, Some(fill(Bounds::new(point(left + cursor_x, top), size(CURSOR_W, text_h)), text_1())))
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(left + line.x_for_index(selected_range.start), top),
                        point(left + line.x_for_index(selected_range.end), top + text_h),
                    ),
                    selection_bg(),
                )),
                None,
            )
        };
        PrepaintState { scroll_x, line: Some(line), cursor, selection }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let line = prepaint.line.take().unwrap();
        let scroll_x = prepaint.scroll_x;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = prepaint.selection.take() {
                window.paint_quad(selection)
            }
            let origin = point(bounds.left() - scroll_x, bounds.top());
            let _ = line.paint(origin, window.line_height(), gpui::TextAlign::Left, None, window, cx);
            if focus_handle.is_focused(window)
                && let Some(cursor) = prepaint.cursor.take()
            {
                window.paint_quad(cursor);
            }
        });
        self.input.update(cx, |input, _cx| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = scroll_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_1()
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::paste_primary))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::ui::test_support::{Painted, app};
    use gpui::{MouseButton, TestAppWindow};

    const WIDTH: f32 = 200.;

    struct Host {
        input: Entity<TextInput>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            // Room on every side, so text drawn past either edge of the input is in the window
            // (and caught), not clipped away by the window itself.
            div().p(px(60.)).child(div().w(px(WIDTH)).flex().font_family(UI_FONT).text_size(px(TEXT_SIZE)).child(self.input.clone()))
        }
    }

    fn open(masked: bool) -> (gpui::TestApp, TestAppWindow<Host>) {
        let mut app = app();
        let w = app.open_window(|window, cx| {
            let input = cx.new(|cx| {
                let mut i = TextInput::new(cx, "Ask");
                i.masked = masked;
                i
            });
            window.focus(&input.read(cx).focus_handle(cx), cx);
            Host { input }
        });
        (app, w)
    }

    /// Draw, then return what's painted, the input's bounds and its state.
    fn frame(w: &mut TestAppWindow<Host>) -> (Painted, Bounds<Pixels>, TextInput) {
        w.draw();
        w.update(|host, window, cx| {
            let i = host.input.read(cx);
            let copy = TextInput {
                focus_handle: i.focus_handle.clone(),
                content: i.content.clone(),
                placeholder: i.placeholder.clone(),
                selected_range: i.selected_range.clone(),
                selection_reversed: i.selection_reversed,
                marked_range: None,
                last_layout: i.last_layout.clone(),
                last_bounds: i.last_bounds,
                scroll_x: i.scroll_x,
                is_selecting: false,
                masked: i.masked,
                list_mode: false,
            };
            (Painted::of(window), i.last_bounds.unwrap(), copy)
        })
    }

    fn long() -> String {
        "abcdefghij".repeat(10)
    }

    #[test]
    fn long_text_stays_inside_the_input_with_the_cursor_in_view() {
        for masked in [false, true] {
            let (_app, mut w) = open(masked);
            w.simulate_input(&long());
            let (painted, bounds, input) = frame(&mut w);
            assert_eq!(input.content.len(), 100, "every character typed");
            assert!(input.last_layout.as_ref().unwrap().width > bounds.size.width, "the text is wider than the input");
            assert!(
                painted.outside(bounds).is_empty(),
                "masked={masked}: painted outside the input: {:?}",
                &painted.outside(bounds)[..3.min(painted.outside(bounds).len())]
            );
            assert!(painted.glyph_right() > bounds.right() - px(12.), "masked={masked}: the end of the text is shown");
            let cursor = painted.quads.iter().find(|q| q.size.width < px(2.)).expect("the cursor is drawn");
            assert!(cursor.right() <= bounds.right() + px(0.5), "masked={masked}: the cursor is inside the input");
        }
    }

    #[test]
    fn home_and_end_scroll_to_each_end() {
        let (_app, mut w) = open(false);
        w.simulate_input(&long());
        w.simulate_keystrokes("home");
        let (painted, bounds, input) = frame(&mut w);
        assert_eq!(input.scroll_x, px(0.), "Home shows the start");
        assert!(painted.outside(bounds).is_empty());
        w.simulate_keystrokes("end");
        let (painted, bounds, input) = frame(&mut w);
        assert!(input.scroll_x > px(0.), "End shows the end again");
        assert!(painted.outside(bounds).is_empty());
    }

    #[test]
    fn deleting_text_brings_the_start_back() {
        let (_app, mut w) = open(false);
        w.simulate_input(&long());
        frame(&mut w);
        for _ in 0..90 {
            w.simulate_keystrokes("backspace");
        }
        let (painted, bounds, input) = frame(&mut w);
        assert_eq!(input.content.len(), 10);
        assert_eq!(input.scroll_x, px(0.), "short text isn't scrolled");
        assert!(painted.outside(bounds).is_empty());
    }

    #[test]
    fn clicks_land_on_the_character_shown_under_the_pointer() {
        let (_app, mut w) = open(false);
        w.simulate_input(&long());
        let (_, bounds, input) = frame(&mut w);
        let y = bounds.center().y;
        w.simulate_click(point(bounds.right() - px(1.), y), MouseButton::Left);
        let (_, _, after) = frame(&mut w);
        assert!(after.selected_range.start >= 98, "a click at the right edge lands at the end, got {}", after.selected_range.start);
        w.simulate_click(point(bounds.left() + px(1.), y), MouseButton::Left);
        let (_, _, after) = frame(&mut w);
        let first_shown = input.last_layout.as_ref().unwrap().closest_index_for_x(input.scroll_x);
        assert!(after.selected_range.start.abs_diff(first_shown) <= 1, "a click at the left edge lands on the first character shown");
        assert!(after.selected_range.start > 50, "not on the hidden start of the text");
    }

    const VIEW: Pixels = px(100.);

    #[test]
    fn short_text_never_scrolls() {
        assert_eq!(scroll_for_cursor(px(0.), px(40.), px(60.), VIEW), px(0.));
        assert_eq!(scroll_for_cursor(px(30.), px(40.), px(60.), VIEW), px(0.));
    }

    #[test]
    fn cursor_past_the_right_edge_scrolls_just_enough() {
        let s = scroll_for_cursor(px(0.), px(250.), px(250.), VIEW);
        assert_eq!(s, px(250.) + CURSOR_W - VIEW);
    }

    #[test]
    fn cursor_left_of_the_view_scrolls_back() {
        assert_eq!(scroll_for_cursor(px(150.), px(20.), px(250.), VIEW), px(20.));
        assert_eq!(scroll_for_cursor(px(150.), px(0.), px(250.), VIEW), px(0.));
    }

    #[test]
    fn visible_cursor_keeps_the_scroll() {
        assert_eq!(scroll_for_cursor(px(80.), px(120.), px(250.), VIEW), px(80.));
    }

    #[test]
    fn deleting_text_never_leaves_empty_space_on_the_right() {
        // Scrolled for a long text, which then shrank to 120 px with the cursor at its end.
        assert_eq!(scroll_for_cursor(px(150.), px(120.), px(120.), VIEW), px(120.) + CURSOR_W - VIEW);
    }
}
