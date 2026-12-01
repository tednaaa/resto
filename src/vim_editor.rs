use std::ops::Range;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Editor, EditorState, InputEvent, Redo, Undo};
use gpui_kit::{
	App, ClipboardItem, Context, Entity, EventEmitter, Focusable as _, FontWeight, Hsla, IntoElement, Keystroke,
	KeystrokeEvent, ParentElement as _, Render, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _,
};

use crate::settings::Shortcut;
use crate::vim::{Effect, Key, Mode, View, Vim};

const DEFAULT_PAGE_LINES: usize = 20;

pub enum VimEditorEvent {
	ModeChanged,
	Leave,
}

pub struct VimEditor {
	state: Entity<EditorState>,
	vim: Vim,
	readonly: bool,
	shown_selection: Range<usize>,
	_subscriptions: Vec<Subscription>,
}

impl EventEmitter<VimEditorEvent> for VimEditor {}

impl VimEditor {
	pub fn new(state: Entity<EditorState>, readonly: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let editor = cx.weak_entity();
		let interceptor = cx.intercept_keystrokes(move |event, window, cx| {
			if let Some(editor) = editor.upgrade() {
				editor.update(cx, |editor, cx| editor.intercept(event, window, cx));
			}
		});

		let changes = cx.subscribe_in(&state, window, |editor, _, event: &InputEvent, _, cx| {
			if matches!(event, InputEvent::Change) {
				editor.on_change(cx);
			}
		});

		let focus_handle = state.read(cx).focus_handle(cx);
		let focus = cx.on_focus(&focus_handle, window, |_, _, cx| cx.notify());
		let blur = cx.on_blur(&focus_handle, window, |_, _, cx| cx.notify());

		Self {
			state,
			vim: Vim::new(),
			readonly,
			shown_selection: 0..0,
			_subscriptions: vec![interceptor, changes, focus, blur],
		}
	}

	pub const fn state(&self) -> &Entity<EditorState> {
		&self.state
	}

	pub fn text(&self, cx: &App) -> String {
		self.state.read(cx).value().to_string()
	}

	pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
		self.state.read(cx).focus_handle(cx).is_focused(window)
	}

	pub fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let text = self.text(cx);
		let cursor = self.state.read(cx).cursor();
		let mode = if text.is_empty() && !self.readonly { Mode::Insert } else { Mode::Normal };
		self.vim.set_mode(&text, mode);
		self.vim.sync_cursor(&text, cursor);
		self.state.update(cx, |state, cx| state.focus(window, cx));
		self.show_selection(cx);
		cx.emit(VimEditorEvent::ModeChanged);
		cx.notify();
	}

	pub fn set_text(&mut self, text: &str, language: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
		self.state.update(cx, |state, cx| {
			state.set_value(text, window, cx);
			if let Some(language) = language {
				state.set_highlighter(language.to_string(), cx);
			}
		});
		self.vim.sync_cursor(text, 0);
		self.shown_selection = self.state.read(cx).selected_range();
		cx.notify();
	}

	fn intercept(&mut self, event: &KeystrokeEvent, window: &mut Window, cx: &mut Context<Self>) {
		if !self.is_focused(window, cx) || Shortcut::from_keystroke(&event.keystroke).is_some() {
			return;
		}

		let key = vim_key(&event.keystroke);
		if self.vim.mode() == Mode::Insert && !Vim::leaves_insert(key) {
			return;
		}

		cx.stop_propagation();
		self.handle_key(key, window, cx);
	}

	fn handle_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
		let text = self.text(cx);
		self.sync_from_editor(&text, cx);

		let clipboard = if key == Key::Char('p') { cx.read_from_clipboard().and_then(|item| item.text()) } else { None };
		let page_lines = self.state.read(cx).visible_row_range().map_or(DEFAULT_PAGE_LINES, |rows| rows.len());
		let view = View { page_lines, readonly: self.readonly, clipboard };

		let previous_mode = self.vim.mode();
		for effect in self.vim.handle_key(key, &text, &view) {
			self.apply(effect, window, cx);
		}
		self.show_selection(cx);

		if self.vim.mode() != previous_mode {
			cx.emit(VimEditorEvent::ModeChanged);
		}
		cx.notify();
	}

	fn apply(&self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
		match effect {
			Effect::Edit { range, text } => self.state.update(cx, |state, cx| {
				state.set_selected_range(range, cx);
				state.replace(text, window, cx);
			}),
			Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
			Effect::Undo => window.dispatch_action(Box::new(Undo), cx),
			Effect::Redo => window.dispatch_action(Box::new(Redo), cx),
			Effect::ScrollLines(lines) => self.state.update(cx, |state, cx| {
				if let Some(line_height) = state.line_height() {
					state.scroll_by_y_f64(-f64::from(lines) * f64::from(line_height), cx);
				}
			}),
			Effect::Leave => cx.emit(VimEditorEvent::Leave),
		}
	}

	fn on_change(&mut self, cx: &mut Context<Self>) {
		if self.vim.mode() == Mode::Insert {
			return;
		}
		let text = self.text(cx);
		self.sync_from_editor(&text, cx);
		self.show_selection(cx);
		cx.notify();
	}

	fn sync_from_editor(&mut self, text: &str, cx: &App) {
		let state = self.state.read(cx);
		if state.selected_range() != self.shown_selection {
			self.vim.sync_cursor(text, state.cursor());
		}
	}

	fn show_selection(&mut self, cx: &mut Context<Self>) {
		let text = self.text(cx);
		let range = self.vim.selection(&text);
		let reversed = self.vim.is_selection_reversed();
		self.shown_selection = self.state.update(cx, |state, cx| {
			state.set_selected_range_with_direction(range, reversed, cx);
			state.selected_range()
		});
	}
}

impl Render for VimEditor {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let mode = self.is_focused(window, cx).then(|| self.vim.mode());

		div()
			.size_full()
			.relative()
			.border_1()
			.rounded_md()
			.overflow_hidden()
			.border_color(theme.border)
			.child(Editor::new(&self.state).bordered(false).readonly(self.readonly).h_full())
			.when_some(mode, |editor, mode| {
				editor.child(
					div()
						.absolute()
						.top_1()
						.right_3()
						.px_1p5()
						.rounded_sm()
						.bg(theme.secondary)
						.text_xs()
						.font_weight(FontWeight::BOLD)
						.text_color(mode_color(mode, cx))
						.child(mode.to_string()),
				)
			})
	}
}

pub fn mode_color(mode: Mode, cx: &App) -> Hsla {
	let theme = cx.theme();
	match mode {
		Mode::Normal => theme.blue,
		Mode::Insert => theme.yellow,
		Mode::Visual | Mode::VisualLine => theme.cyan,
		Mode::Operator(_) => theme.green,
	}
}

pub fn typed_char(keystroke: &Keystroke) -> Option<char> {
	keystroke.key_char.as_deref().and_then(single_char).filter(char::is_ascii).or_else(|| {
		let character = single_char(&keystroke.key)?;
		Some(if keystroke.modifiers.shift { character.to_ascii_uppercase() } else { character })
	})
}

fn single_char(text: &str) -> Option<char> {
	let mut characters = text.chars();
	let character = characters.next()?;
	characters.next().is_none().then_some(character)
}

fn vim_key(keystroke: &Keystroke) -> Key {
	match keystroke.key.as_str() {
		"escape" => return Key::Escape,
		"enter" => return Key::Enter,
		_ => {},
	}

	let modifiers = &keystroke.modifiers;
	if modifiers.control {
		return single_char(&keystroke.key).map_or(Key::Other, Key::Ctrl);
	}
	if modifiers.alt || modifiers.platform {
		return Key::Other;
	}

	typed_char(keystroke).map_or(Key::Other, Key::Char)
}
