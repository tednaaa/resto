use chrono::Local;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
	App, ClickEvent, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
	Render, Stateful, StatefulInteractiveElement as _, Styled as _, Window, deferred, div, prelude::FluentBuilder as _,
	relative, rems, transparent_black,
};

use crate::app::{RequestTab, ResponseTab, Resto, Screen};
use crate::request::HttpMethod;

const HELP_LINES: &[&str] = &[
	"Navigation:",
	"  Tab        - Switch focus between history and request",
	"  ] / [      - Next / previous request tab",
	"  } / {      - Switch response tab",
	"  q          - Quit application",
	"",
	"Request Building:",
	"  u          - Edit URL (paste a curl command here)",
	"  e          - Edit focused request headers/body/query",
	"  r          - Inspect focused response body/headers",
	"  m          - Choose HTTP method (Tab, Shift-Tab, Enter)",
	"  Enter      - Send request",
	"  Ctrl-c     - Clear history (press twice)",
	"",
	"History:",
	"  j / k      - Select request",
	"  Enter      - Restore request and response",
	"  dd         - Delete request",
	"  /          - Filter by URL",
	"",
	"Settings:",
	"  Ctrl-,     - Open / close settings",
	"  Ctrl-= / - - Zoom in / out",
	"  Ctrl-0     - Reset zoom",
	"",
	"Editors use vim keys; Esc in NORMAL returns here.",
	"",
	"Press Esc to close this help screen.",
];

impl Render for Resto {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		let theme = cx.theme();

		v_flex()
			.id("resto")
			.size_full()
			.relative()
			.bg(theme.background)
			.text_color(theme.foreground)
			.track_focus(&self.focus_handle)
			.key_context("Resto")
			.on_key_down(cx.listener(Self::on_key_down))
			.map(|root| match self.screen {
				Screen::Main => root
					.child(h_flex().flex_1().min_h_0().child(self.render_history(window, cx)).child(self.render_workspace(cx))),
				Screen::Settings => root.child(self.render_settings(cx)),
			})
			.when(self.help_visible, |root| root.child(render_help(cx)))
			.children(self.render_font_picker(cx))
	}
}

impl Resto {
	fn render_history(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let muted = theme.muted_foreground;
		let active = theme.list_active;
		let hover = theme.list_hover;
		let focused = self.history_focus_handle.is_focused(window);

		let entries = self.visible_entries();
		let selected_id = self.current_entry().map(|entry| entry.id.clone());

		v_flex()
			.id("history")
			.track_focus(&self.history_focus_handle)
			.w(rems(18.75))
			.h_full()
			.flex_none()
			.border_r_1()
			.border_color(if focused { theme.blue } else { theme.border })
			.bg(theme.sidebar)
			.child(
				v_flex()
					.px_3()
					.py_2()
					.gap_2()
					.child(
						h_flex().justify_between().child(div().text_sm().text_color(muted).child("History")).child(
							Button::new("open-settings")
								.ghost()
								.xsmall()
								.icon(IconName::Settings)
								.tooltip("Settings (Ctrl-,)")
								.on_click(cx.listener(|app, _, window, cx| app.open_settings(window, cx))),
						),
					)
					.child(Input::new(&self.history_filter).small()),
			)
			.child(
				v_flex()
					.id("history-entries")
					.flex_1()
					.overflow_y_scroll()
					.when(entries.is_empty(), |list| {
						list.child(div().px_3().py_2().text_sm().text_color(muted).child("No request history"))
					})
					.children(entries.into_iter().enumerate().map(|(index, entry)| {
						let id = entry.id.clone();
						let (status, status_color) = entry.response.as_ref().map_or_else(
							|| ("ERR".to_string(), theme.red),
							|response| (response.status_code.to_string(), status_color(response.status_code, cx)),
						);
						let duration = entry.response.as_ref().map(|response| format!("{} ms", response.response_time));

						v_flex()
							.id(("history-entry", index))
							.px_3()
							.py_1()
							.gap_0p5()
							.text_sm()
							.cursor_pointer()
							.when(selected_id.as_ref() == Some(&entry.id), |row| row.bg(active))
							.hover(|row| row.bg(hover))
							.child(
								h_flex()
									.gap_2()
									.child(
										div()
											.w(rems(3.5))
											.flex_none()
											.font_weight(FontWeight::BOLD)
											.text_color(method_color(entry.request.method, cx))
											.child(entry.request.method.as_str().to_string()),
									)
									.child(div().flex_1().min_w_0().truncate().child(entry.request.url.clone())),
							)
							.child(
								h_flex()
									.gap_2()
									.text_xs()
									.text_color(muted)
									.child(div().text_color(status_color).child(status))
									.child(entry.created_at.with_timezone(&Local).format("%d.%m %H:%M:%S").to_string())
									.children(duration),
							)
							.on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
								if event.click_count() > 1 {
									app.restore_entry(&id, window, cx);
								} else {
									app.select_entry(&id, window, cx);
								}
							}))
					})),
			)
	}

	fn render_workspace(&self, cx: &Context<Self>) -> impl IntoElement {
		v_flex()
			.flex_1()
			.min_w_0()
			.h_full()
			.p_3()
			.gap_3()
			.child(self.render_url_bar(cx))
			.child(self.render_request(cx))
			.child(self.render_response(cx))
	}

	fn render_url_bar(&self, cx: &Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let method = self.current_request.method;

		h_flex()
			.h(rems(2.25))
			.flex_none()
			.gap_2()
			.child(
				div()
					.w(rems(6.5))
					.h_full()
					.flex_none()
					.relative()
					.on_mouse_down_out(cx.listener(|app, _, _, cx| {
						if app.method_picker.is_some() {
							app.close_method_picker(cx);
						}
					}))
					.child(
						h_flex()
							.id("method")
							.size_full()
							.px_2()
							.justify_between()
							.rounded_md()
							.border_1()
							.border_color(if self.method_picker.is_some() { theme.blue } else { theme.border })
							.cursor_pointer()
							.font_weight(FontWeight::BOLD)
							.text_color(method_color(method, cx))
							.child(method.as_str())
							.child(Icon::new(IconName::ChevronDown).small().text_color(theme.muted_foreground))
							.on_click(cx.listener(|app, _, window, cx| app.toggle_method_picker(window, cx))),
					)
					.when_some(self.method_picker, |picker, highlighted| {
						picker.child(deferred(self.render_method_list(highlighted, cx)).with_priority(1))
					}),
			)
			.child(div().flex_1().h_full().child(self.url_editor.clone()))
			.child(
				Button::new("send")
					.primary()
					.label(if self.loading { "Sending…" } else { "Send" })
					.on_click(cx.listener(|app, _, window, cx| app.send_request(window, cx))),
			)
	}

	fn render_method_list(&self, highlighted: HttpMethod, cx: &Context<Self>) -> impl IntoElement {
		let theme = cx.theme();

		v_flex()
			.absolute()
			.top(rems(2.5))
			.left_0()
			.w_full()
			.p_1()
			.rounded_md()
			.border_1()
			.border_color(theme.border)
			.bg(theme.popover)
			.shadow_md()
			.children(HttpMethod::ALL.into_iter().map(|method| {
				div()
					.id(method.as_str())
					.px_2()
					.py_0p5()
					.rounded_sm()
					.cursor_pointer()
					.font_weight(FontWeight::BOLD)
					.text_color(method_color(method, cx))
					.when(method == highlighted, |item| item.bg(theme.list_active))
					.hover(|item| item.bg(theme.list_hover))
					.child(method.as_str())
					.on_click(cx.listener(move |app, _, _, cx| app.choose_method(method, cx)))
			}))
	}

	fn render_request(&self, cx: &Context<Self>) -> impl IntoElement {
		v_flex()
			.flex_basis(relative(0.4))
			.flex_grow(1.)
			.min_h_0()
			.gap_1()
			.child(h_flex().children(RequestTab::ALL.into_iter().map(|tab| {
				render_tab(("request-tab", tab as usize), tab.label(), tab == self.request_tab, cx).on_click(cx.listener(
					move |app, _, _, cx| {
						app.request_tab = tab;
						cx.notify();
					},
				))
			})))
			.child(div().flex_1().min_h_0().child(self.request_editor().clone()))
	}

	fn render_response(&self, cx: &Context<Self>) -> impl IntoElement {
		v_flex()
			.flex_basis(relative(0.6))
			.flex_grow(1.)
			.min_h_0()
			.gap_1()
			.child(
				h_flex()
					.justify_between()
					.child(h_flex().children(ResponseTab::ALL.into_iter().map(|tab| {
						render_tab(("response-tab", tab as usize), tab.label(), tab == self.response_tab, cx).on_click(cx.listener(
							move |app, _, _, cx| {
								app.response_tab = tab;
								cx.notify();
							},
						))
					})))
					.child(self.render_response_summary(cx)),
			)
			.child(div().flex_1().min_h_0().child(self.response_editor().clone()))
	}

	fn render_response_summary(&self, cx: &Context<Self>) -> impl IntoElement {
		let muted = cx.theme().muted_foreground;
		let summary = h_flex().gap_3().px_2().text_sm();

		if self.loading {
			return summary.child(div().text_color(muted).child("Sending…"));
		}

		let Some(entry) = self.current_entry() else {
			return summary.child(div().text_color(muted).child("No response yet"));
		};

		match &entry.response {
			Some(response) => summary
				.child(
					div()
						.font_weight(FontWeight::BOLD)
						.text_color(status_color(response.status_code, cx))
						.child(format!("{} {}", response.status_code, response.status_text)),
				)
				.child(div().text_color(muted).child(format!("{} ms", response.response_time)))
				.child(div().text_color(muted).child(response.formatted_size()))
				.when(entry.body_truncated, |summary| summary.child(div().text_color(muted).child("truncated"))),
			None => summary.child(div().text_color(cx.theme().red).child(entry.error.clone().unwrap_or_default())),
		}
	}
}

fn render_tab(id: impl Into<ElementId>, label: &'static str, active: bool, cx: &App) -> Stateful<Div> {
	let theme = cx.theme();
	let color = if active { theme.yellow } else { theme.muted_foreground };

	div()
		.id(id)
		.px_3()
		.py_1()
		.text_sm()
		.cursor_pointer()
		.border_b_2()
		.border_color(if active { theme.yellow } else { transparent_black() })
		.text_color(color)
		.child(label)
}

fn render_help(cx: &App) -> impl IntoElement {
	let theme = cx.theme();

	div().absolute().inset_0().flex().items_center().justify_center().bg(theme.overlay).child(
		v_flex()
			.w(rems(35.))
			.p_4()
			.rounded_lg()
			.border_1()
			.border_color(theme.yellow)
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.font_family(theme.mono_font_family.clone())
			.children(HELP_LINES.iter().map(|line| div().min_h(rems(1.25)).child(*line))),
	)
}

pub fn method_color(method: HttpMethod, cx: &App) -> Hsla {
	let theme = cx.theme();
	match method {
		HttpMethod::Get => theme.green,
		HttpMethod::Post => theme.blue,
		HttpMethod::Put => theme.magenta,
		HttpMethod::Patch => theme.magenta_light,
		HttpMethod::Delete => theme.red,
		HttpMethod::Head => theme.cyan,
		HttpMethod::Options => theme.yellow,
	}
}

pub fn status_color(status_code: u16, cx: &App) -> Hsla {
	let theme = cx.theme();
	match status_code {
		200..=299 => theme.green,
		300..=399 => theme.yellow,
		400..=499 => theme.red,
		500..=599 => theme.magenta,
		_ => theme.foreground,
	}
}
