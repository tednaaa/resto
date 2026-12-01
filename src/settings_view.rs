use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
	AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, ParentElement as _,
	StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems, transparent_black,
};

use crate::app::{Resto, Screen};
use crate::settings::ThemePreference;
use crate::vim_editor::typed_char;

const VISIBLE_FONTS: usize = 12;
const DEFAULT_FONT_LABEL: &str = "Default";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingRow {
	Theme,
	InterfaceFont,
	EditorFont,
	Zoom,
}

impl SettingRow {
	const ALL: [Self; 4] = [Self::Theme, Self::InterfaceFont, Self::EditorFont, Self::Zoom];

	const fn label(self) -> &'static str {
		match self {
			Self::Theme => "Theme",
			Self::InterfaceFont => "Interface font",
			Self::EditorFont => "Editor font",
			Self::Zoom => "Zoom",
		}
	}

	fn step(self, step: isize) -> Self {
		let index = Self::ALL.iter().position(|row| *row == self).unwrap_or(0);
		Self::ALL[index.saturating_add_signed(step).min(Self::ALL.len() - 1)]
	}

	const fn font_target(self) -> Option<FontTarget> {
		match self {
			Self::InterfaceFont => Some(FontTarget::Interface),
			Self::EditorFont => Some(FontTarget::Editor),
			Self::Theme | Self::Zoom => None,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontTarget {
	Interface,
	Editor,
}

pub struct FontPicker {
	target: FontTarget,
	query: String,
	selected: usize,
}

impl FontPicker {
	fn matches<'a>(&self, fonts: &'a [String]) -> Vec<Option<&'a str>> {
		let query = self.query.to_lowercase();
		let default = DEFAULT_FONT_LABEL.to_lowercase().contains(&query).then_some(None);
		default
			.into_iter()
			.chain(fonts.iter().filter(|font| font.to_lowercase().contains(&query)).map(|font| Some(font.as_str())))
			.collect()
	}
}

enum PickerKey {
	Close,
	Confirm,
	Move(isize),
	Erase,
	Type(String),
}

impl Resto {
	pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.screen = Screen::Settings;
		self.method_picker = None;
		self.help_visible = false;
		self.focus_handle.focus(window, cx);
		cx.notify();
	}

	pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.screen = Screen::Main;
		self.font_picker = None;
		self.focus_handle.focus(window, cx);
		cx.notify();
	}

	pub fn handle_settings_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
		if self.font_picker.is_some() {
			self.handle_font_picker_key(keystroke, window, cx);
			return;
		}

		match (keystroke.key.as_str(), typed_char(keystroke)) {
			("escape", _) | (_, Some('q')) => self.close_settings(window, cx),
			("down", _) | (_, Some('j')) => self.settings_row = self.settings_row.step(1),
			("up", _) | (_, Some('k')) => self.settings_row = self.settings_row.step(-1),
			("left", _) | (_, Some('h')) => self.change_setting(self.settings_row, false, window, cx),
			("right" | "enter", _) | (_, Some('l')) => self.change_setting(self.settings_row, true, window, cx),
			_ => return,
		}
		cx.notify();
	}

	fn change_setting(&mut self, row: SettingRow, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
		self.settings_row = row;
		match row {
			SettingRow::Theme => {
				let theme = self.settings.theme;
				self.settings.theme = if forward { theme.next() } else { theme.previous() };
			},
			SettingRow::InterfaceFont | SettingRow::EditorFont => {
				if forward && let Some(target) = row.font_target() {
					self.open_font_picker(target, cx);
				}
				return;
			},
			SettingRow::Zoom if forward => self.settings.zoom_in(),
			SettingRow::Zoom => self.settings.zoom_out(),
		}
		self.apply_settings(window, cx);
	}

	fn set_theme(&mut self, theme: ThemePreference, window: &mut Window, cx: &mut Context<Self>) {
		self.settings_row = SettingRow::Theme;
		self.settings.theme = theme;
		self.apply_settings(window, cx);
	}

	fn open_font_picker(&mut self, target: FontTarget, cx: &mut Context<Self>) {
		if self.fonts.is_empty() {
			self.fonts = cx.text_system().all_font_names().into_iter().filter(|font| !font.starts_with('.')).collect();
		}
		let current = match target {
			FontTarget::Interface => self.settings.interface_font.as_deref(),
			FontTarget::Editor => self.settings.editor_font.as_deref(),
		};
		let picker = FontPicker { target, query: String::new(), selected: 0 };
		let selected = picker.matches(&self.fonts).iter().position(|font| *font == current).unwrap_or(0);
		self.font_picker = Some(FontPicker { selected, ..picker });
		cx.notify();
	}

	fn handle_font_picker_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
		let Some(key) = picker_key(keystroke) else {
			return;
		};
		let Some(picker) = &mut self.font_picker else {
			return;
		};

		match key {
			PickerKey::Close => self.font_picker = None,
			PickerKey::Confirm => {
				let choice = picker.selected;
				self.confirm_font(choice, window, cx);
			},
			PickerKey::Move(step) => {
				let last = picker.matches(&self.fonts).len().saturating_sub(1);
				picker.selected = picker.selected.saturating_add_signed(step).min(last);
			},
			PickerKey::Erase => {
				picker.query.pop();
				picker.selected = 0;
			},
			PickerKey::Type(text) => {
				picker.query.push_str(&text);
				picker.selected = 0;
			},
		}
		cx.notify();
	}

	fn confirm_font(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
		let Some(picker) = self.font_picker.take() else {
			return;
		};
		let Some(font) = picker.matches(&self.fonts).get(index).map(|font| font.map(str::to_string)) else {
			return;
		};
		match picker.target {
			FontTarget::Interface => self.settings.interface_font = font,
			FontTarget::Editor => self.settings.editor_font = font,
		}
		self.apply_settings(window, cx);
	}

	pub fn render_settings(&self, cx: &Context<Self>) -> impl IntoElement {
		let muted = cx.theme().muted_foreground;

		v_flex().id("settings").flex_1().min_h_0().items_center().overflow_y_scroll().p_6().child(
			v_flex()
				.w(rems(40.))
				.gap_1()
				.child(
					h_flex()
						.pb_3()
						.gap_2()
						.child(
							Button::new("close-settings")
								.ghost()
								.small()
								.icon(IconName::ArrowLeft)
								.tooltip("Back (Esc)")
								.on_click(cx.listener(|app, _, window, cx| app.close_settings(window, cx))),
						)
						.child(div().text_xl().font_weight(FontWeight::BOLD).child("Settings")),
				)
				.children(SettingRow::ALL.into_iter().enumerate().map(|(index, row)| self.render_setting_row(index, row, cx)))
				.child(
					div().pt_3().text_sm().text_color(muted).child("Select: j/k | Change: h/l | Choose font: Enter | Back: Esc"),
				)
				.child(div().pt_6().text_sm().text_color(muted).child(format!(
					"{} v{}",
					env!("CARGO_PKG_NAME"),
					env!("CARGO_PKG_VERSION")
				))),
		)
	}

	fn render_setting_row(&self, index: usize, row: SettingRow, cx: &Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let selected = row == self.settings_row;

		h_flex()
			.id(("setting", index))
			.h(rems(2.75))
			.px_3()
			.gap_3()
			.justify_between()
			.rounded_md()
			.border_1()
			.border_color(if selected { theme.blue } else { transparent_black() })
			.when(selected, |row| row.bg(theme.list_active))
			.cursor_pointer()
			.child(div().child(row.label()))
			.child(self.render_setting_value(row, cx))
			.on_click(cx.listener(move |app, _, _, cx| {
				app.settings_row = row;
				if let Some(target) = row.font_target() {
					app.open_font_picker(target, cx);
				}
				cx.notify();
			}))
	}

	fn render_setting_value(&self, row: SettingRow, cx: &Context<Self>) -> AnyElement {
		let theme = cx.theme();
		match row {
			SettingRow::Theme => h_flex()
				.gap_1()
				.children(ThemePreference::ALL.into_iter().enumerate().map(|(index, option)| {
					let active = option == self.settings.theme;
					div()
						.id(("theme-option", index))
						.px_2()
						.py_0p5()
						.rounded_md()
						.text_sm()
						.when(active, |option| option.bg(theme.primary).text_color(theme.primary_foreground))
						.when(!active, |option| option.text_color(theme.muted_foreground))
						.child(option.label())
						.on_click(cx.listener(move |app, _, window, cx| app.set_theme(option, window, cx)))
				}))
				.into_any_element(),
			SettingRow::InterfaceFont => render_font_name(self.settings.interface_font.as_deref(), &theme.font_family),
			SettingRow::EditorFont => render_font_name(self.settings.editor_font.as_deref(), &theme.mono_font_family),
			SettingRow::Zoom => h_flex()
				.gap_2()
				.child(Button::new("zoom-out").ghost().small().label("−").on_click(cx.listener(|app, _, window, cx| {
					app.change_setting(SettingRow::Zoom, false, window, cx);
				})))
				.child(div().w(rems(3.)).text_center().child(format!("{}%", self.settings.zoom)))
				.child(Button::new("zoom-in").ghost().small().label("+").on_click(cx.listener(|app, _, window, cx| {
					app.change_setting(SettingRow::Zoom, true, window, cx);
				})))
				.into_any_element(),
		}
	}

	pub fn render_font_picker(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
		let picker = self.font_picker.as_ref()?;
		let theme = cx.theme();
		let matches = picker.matches(&self.fonts);
		let start = picker.selected.saturating_sub(VISIBLE_FONTS / 2).min(matches.len().saturating_sub(VISIBLE_FONTS));
		let title = match picker.target {
			FontTarget::Interface => "Interface font",
			FontTarget::Editor => "Editor font",
		};

		Some(
			div().absolute().inset_0().flex().items_center().justify_center().bg(theme.overlay).child(
				v_flex()
					.w(rems(30.))
					.p_3()
					.gap_2()
					.rounded_lg()
					.border_1()
					.border_color(theme.blue)
					.bg(theme.popover)
					.text_color(theme.popover_foreground)
					.child(div().text_sm().text_color(theme.muted_foreground).child(title))
					.child(
						div().px_2().py_1().rounded_md().border_1().border_color(theme.border).child(format!("{}▏", picker.query)),
					)
					.when(matches.is_empty(), |list| {
						list.child(div().px_2().text_sm().text_color(theme.muted_foreground).child("No fonts found"))
					})
					.children(matches.iter().enumerate().skip(start).take(VISIBLE_FONTS).map(|(index, font)| {
						let selected = index == picker.selected;
						div()
							.id(("font", index))
							.px_2()
							.py_0p5()
							.rounded_md()
							.cursor_pointer()
							.truncate()
							.when(selected, |row| row.bg(theme.list_active))
							.hover(|row| row.bg(theme.list_hover))
							.when_some(*font, |row, font| row.font_family(font.to_string()))
							.child(font.unwrap_or(DEFAULT_FONT_LABEL).to_string())
							.on_click(cx.listener(move |app, _, window, cx| app.confirm_font(index, window, cx)))
					}))
					.child(
						div()
							.text_xs()
							.text_color(theme.muted_foreground)
							.child("Type to search | Move: Up/Down, Ctrl-n/p | Apply: Enter | Cancel: Esc"),
					),
			),
		)
	}
}

fn render_font_name(font: Option<&str>, applied: &str) -> AnyElement {
	div()
		.text_sm()
		.font_family(applied.to_string())
		.child(font.unwrap_or(DEFAULT_FONT_LABEL).to_string())
		.into_any_element()
}

fn picker_key(keystroke: &Keystroke) -> Option<PickerKey> {
	let modifiers = &keystroke.modifiers;
	match keystroke.key.as_str() {
		"escape" => Some(PickerKey::Close),
		"enter" => Some(PickerKey::Confirm),
		"up" => Some(PickerKey::Move(-1)),
		"down" => Some(PickerKey::Move(1)),
		"backspace" => Some(PickerKey::Erase),
		"p" | "k" if modifiers.control => Some(PickerKey::Move(-1)),
		"n" | "j" if modifiers.control => Some(PickerKey::Move(1)),
		_ if modifiers.control || modifiers.alt || modifiers.platform => None,
		_ => keystroke.key_char.clone().filter(|text| !text.is_empty()).map(PickerKey::Type),
	}
}
