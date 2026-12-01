use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
	App, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
	Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px, relative,
	transparent_black,
};

use crate::app::{RequestTab, ResponseTab, Resto};
use crate::request::HttpMethod;
use crate::vim::Mode;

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
	"  m / M      - Change HTTP method (forward/backward)",
	"  Enter      - Send request",
	"  Ctrl-c     - Clear history",
	"",
	"History:",
	"  j / k      - Select request",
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
			.child(h_flex().flex_1().min_h_0().child(self.render_history(window, cx)).child(self.render_workspace(cx)))
			.child(self.render_status_bar(window, cx))
			.when(self.help_visible, |root| root.child(render_help(cx)))
	}
}

impl Resto {
	fn render_history(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let muted = theme.muted_foreground;
		let active = theme.list_active;
		let hover = theme.list_hover;
		let focused = self.history_focus_handle.is_focused(window);

		v_flex()
			.id("history")
			.track_focus(&self.history_focus_handle)
			.w(px(260.))
			.h_full()
			.flex_none()
			.border_r_1()
			.border_color(if focused { theme.blue } else { theme.border })
			.bg(theme.sidebar)
			.child(div().px_3().py_2().text_sm().text_color(muted).child("History"))
			.child(
				v_flex()
					.id("history-entries")
					.flex_1()
					.overflow_y_scroll()
					.when(self.responses.is_empty(), |list| {
						list.child(div().px_3().py_2().text_sm().text_color(muted).child("No request history"))
					})
					.children(self.responses.iter().enumerate().map(|(index, response)| {
						h_flex()
							.id(("history-entry", index))
							.px_3()
							.py_1()
							.gap_2()
							.text_sm()
							.cursor_pointer()
							.when(self.selected_response == Some(index), |row| row.bg(active))
							.hover(|row| row.bg(hover))
							.child(div().text_color(status_color(response.status_code, cx)).child(response.status_code.to_string()))
							.child(div().text_color(muted).child(response.created_at.format("%H:%M:%S").to_string()))
							.child(div().text_color(muted).child(format!("{}ms", response.response_time)))
							.on_click(cx.listener(move |app, _, window, cx| app.select_response(index, window, cx)))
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
		let method = &self.current_request.method;

		h_flex()
			.h(px(36.))
			.flex_none()
			.gap_2()
			.child(
				div()
					.id("method")
					.w(px(84.))
					.h_full()
					.flex()
					.items_center()
					.justify_center()
					.rounded_md()
					.border_1()
					.border_color(theme.border)
					.cursor_pointer()
					.font_weight(FontWeight::BOLD)
					.text_color(method_color(method, cx))
					.child(method.as_str().to_string())
					.on_click(cx.listener(|app, _, _, cx| app.cycle_method(cx))),
			)
			.child(div().flex_1().h_full().child(self.url_editor.clone()))
			.child(
				Button::new("send")
					.primary()
					.label(if self.loading { "Sending…" } else { "Send" })
					.on_click(cx.listener(|app, _, window, cx| app.send_request(window, cx))),
			)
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

		match self.current_response() {
			Some(response) => summary
				.child(
					div()
						.font_weight(FontWeight::BOLD)
						.text_color(status_color(response.status_code, cx))
						.child(format!("{} {}", response.status_code, response.status_text)),
				)
				.child(div().text_color(muted).child(format!("{} ms", response.response_time)))
				.child(div().text_color(muted).child(response.formatted_size())),
			None => summary.child(div().text_color(muted).child("No response yet")),
		}
	}

	fn render_status_bar(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
		let theme = cx.theme();
		let mode = self.focused_editor_mode(window, cx);

		let (message, color) = match (&self.error_message, mode) {
			(Some(error), _) => (format!("Error: {error}"), theme.red),
			(None, Some(Mode::Normal)) => ("Leave editor: Esc".to_string(), theme.yellow),
			(None, Some(_)) => (String::new(), theme.yellow),
			(None, None) => {
				("Help: ? | Switch focus: Tab | Change method: m/M | Send request: Enter".to_string(), theme.yellow)
			},
		};

		h_flex()
			.h(px(26.))
			.flex_none()
			.px_3()
			.gap_3()
			.text_sm()
			.border_t_1()
			.border_color(theme.border)
			.bg(theme.status_bar)
			.when_some(mode, |bar, mode| {
				bar.child(div().font_weight(FontWeight::BOLD).text_color(theme.cyan).child(format!("-- {mode} --")))
			})
			.child(div().flex_1().text_color(color).child(message))
			.child(div().text_color(theme.magenta).child(format!(
				"{} v{}",
				env!("CARGO_PKG_NAME"),
				env!("CARGO_PKG_VERSION")
			)))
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
			.w(px(560.))
			.p_4()
			.rounded_lg()
			.border_1()
			.border_color(theme.yellow)
			.bg(theme.popover)
			.text_color(theme.popover_foreground)
			.font_family(theme.mono_font_family.clone())
			.children(HELP_LINES.iter().map(|line| div().min_h(px(20.)).child(*line))),
	)
}

pub fn method_color(method: &HttpMethod, cx: &App) -> Hsla {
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
