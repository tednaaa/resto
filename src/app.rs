use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{EditorState, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::{
	App, AppContext as _, Context, Entity, FocusHandle, KeyDownEvent, Keystroke, SharedString, Subscription, Window,
};

use crate::curl::parse_curl;
use crate::history::{History, HistoryEntry};
use crate::http_client::HttpClient;
use crate::request::{HttpMethod, HttpRequest};
use crate::response::HttpResponse;
use crate::settings::{Settings, Shortcut, ThemePreference};
use crate::settings_view::{FontPicker, SettingRow};
use crate::utils::parse_key_values::parse_key_values;
use crate::vim_editor::{VimEditor, VimEditorEvent, typed_char};

pub type RequestResult = Result<HttpResponse, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestTab {
	Headers,
	Body,
	Query,
}

impl RequestTab {
	pub const ALL: [Self; 3] = [Self::Headers, Self::Body, Self::Query];

	pub const fn label(self) -> &'static str {
		match self {
			Self::Headers => "Headers",
			Self::Body => "Body",
			Self::Query => "Query",
		}
	}

	const fn next(self) -> Self {
		match self {
			Self::Headers => Self::Body,
			Self::Body => Self::Query,
			Self::Query => Self::Headers,
		}
	}

	const fn previous(self) -> Self {
		match self {
			Self::Headers => Self::Query,
			Self::Body => Self::Headers,
			Self::Query => Self::Body,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseTab {
	Body,
	Headers,
}

impl ResponseTab {
	pub const ALL: [Self; 2] = [Self::Body, Self::Headers];

	pub const fn label(self) -> &'static str {
		match self {
			Self::Body => "Body",
			Self::Headers => "Headers",
		}
	}

	const fn toggle(self) -> Self {
		match self {
			Self::Body => Self::Headers,
			Self::Headers => Self::Body,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
	Main,
	Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingKey {
	None,
	Delete,
	ClearHistory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestField {
	Url,
	Headers,
	Body,
	Query,
}

pub struct Resto {
	pub focus_handle: FocusHandle,
	pub history_focus_handle: FocusHandle,
	pub current_request: HttpRequest,
	pub history: History,
	pub selected_entry: Option<String>,
	pub history_filter: Entity<InputState>,
	pub filter_text: String,
	pub url_editor: Entity<VimEditor>,
	pub headers_editor: Entity<VimEditor>,
	pub body_editor: Entity<VimEditor>,
	pub query_editor: Entity<VimEditor>,
	pub response_body_editor: Entity<VimEditor>,
	pub response_headers_editor: Entity<VimEditor>,
	pub loading: bool,
	pub request_tab: RequestTab,
	pub response_tab: ResponseTab,
	pub help_visible: bool,
	pub pending_key: PendingKey,
	pub screen: Screen,
	pub settings: Settings,
	pub settings_row: SettingRow,
	pub font_picker: Option<FontPicker>,
	pub method_picker: Option<HttpMethod>,
	pub fonts: Vec<String>,
	http_client: HttpClient,
	runtime: tokio::runtime::Handle,
	_subscriptions: Vec<Subscription>,
}

impl Resto {
	pub fn new(runtime: tokio::runtime::Handle, window: &mut Window, cx: &mut Context<Self>) -> Self {
		let url_editor = create_editor(None, false, false, window, cx);
		let headers_editor = create_editor(None, true, false, window, cx);
		let body_editor = create_editor(Some("json"), true, false, window, cx);
		let query_editor = create_editor(None, true, false, window, cx);
		let response_body_editor = create_editor(Some("json"), true, true, window, cx);
		let response_headers_editor = create_editor(None, true, true, window, cx);
		let history_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by URL"));

		let mut subscriptions = Vec::new();

		for (editor, field) in [
			(&url_editor, RequestField::Url),
			(&headers_editor, RequestField::Headers),
			(&body_editor, RequestField::Body),
			(&query_editor, RequestField::Query),
		] {
			let state = editor.read(cx).state().clone();
			subscriptions.push(cx.subscribe_in(&state, window, move |app, _, event: &InputEvent, _, cx| {
				if matches!(event, InputEvent::Change) {
					app.apply_field(field, cx);
				}
			}));
		}

		for editor in
			[&url_editor, &headers_editor, &body_editor, &query_editor, &response_body_editor, &response_headers_editor]
		{
			subscriptions.push(cx.subscribe_in(editor, window, Self::on_editor_event));
		}

		subscriptions.push(cx.subscribe_in(&history_filter, window, Self::on_filter_event));

		let app = cx.weak_entity();
		subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
			let Some(shortcut) = Shortcut::from_keystroke(&event.keystroke) else {
				return;
			};
			cx.stop_propagation();
			if let Some(app) = app.upgrade() {
				app.update(cx, |app, cx| app.run_shortcut(shortcut, window, cx));
			}
		}));

		subscriptions.push(cx.observe_window_appearance(window, |app, window, cx| {
			if app.settings.theme == ThemePreference::System {
				app.settings.apply(window, cx);
			}
		}));

		let settings = Settings::load(&Settings::default_path());
		settings.apply(window, cx);

		let focus_handle = cx.focus_handle();
		focus_handle.focus(window, cx);

		let resto = Self {
			focus_handle,
			history_focus_handle: cx.focus_handle(),
			current_request: HttpRequest::new(),
			history: History::load_default(),
			selected_entry: None,
			history_filter,
			filter_text: String::new(),
			url_editor,
			headers_editor,
			body_editor,
			query_editor,
			response_body_editor,
			response_headers_editor,
			loading: false,
			request_tab: RequestTab::Headers,
			response_tab: ResponseTab::Body,
			help_visible: false,
			pending_key: PendingKey::None,
			screen: Screen::Main,
			settings,
			settings_row: SettingRow::Theme,
			font_picker: None,
			method_picker: None,
			fonts: Vec::new(),
			http_client: HttpClient::new(),
			runtime,
			_subscriptions: subscriptions,
		};
		resto.show_response(window, cx);
		resto
	}

	pub const fn request_editor(&self) -> &Entity<VimEditor> {
		match self.request_tab {
			RequestTab::Headers => &self.headers_editor,
			RequestTab::Body => &self.body_editor,
			RequestTab::Query => &self.query_editor,
		}
	}

	pub const fn response_editor(&self) -> &Entity<VimEditor> {
		match self.response_tab {
			ResponseTab::Body => &self.response_body_editor,
			ResponseTab::Headers => &self.response_headers_editor,
		}
	}

	pub fn visible_entries(&self) -> Vec<&HistoryEntry> {
		self.history.newest_first(&self.filter_text)
	}

	pub fn current_entry(&self) -> Option<&HistoryEntry> {
		self.selected_entry.as_ref().map_or_else(|| self.history.entries().last(), |id| self.history.get(id))
	}

	pub fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
		let keystroke = &event.keystroke;
		let history_focused = self.history_focus_handle.is_focused(window);

		if !history_focused && !self.focus_handle.is_focused(window) {
			return;
		}

		if self.screen == Screen::Settings {
			self.handle_settings_key(keystroke, window, cx);
			return;
		}

		if let Some(highlighted) = self.method_picker {
			self.handle_method_picker_key(keystroke, highlighted, cx);
			return;
		}

		if keystroke.modifiers.control && keystroke.key == "c" {
			self.request_clear_history(window, cx);
			return;
		}

		let pending_key = std::mem::replace(&mut self.pending_key, PendingKey::None);
		if history_focused {
			self.handle_history_key(keystroke, pending_key, window, cx);
		} else {
			self.handle_app_key(keystroke, window, cx);
		}
	}

	pub fn select_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
		self.selected_entry = Some(id.to_string());
		self.show_response(window, cx);
		cx.notify();
	}

	pub fn restore_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
		let Some(entry) = self.history.get(id) else {
			return;
		};
		self.current_request = entry.request.clone();
		self.selected_entry = Some(id.to_string());
		self.fill_request_editors(window, cx);
		self.show_response(window, cx);
		self.focus_handle.focus(window, cx);
		cx.notify();
	}

	pub fn toggle_method_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.method_picker = match self.method_picker {
			Some(_) => None,
			None => Some(self.current_request.method),
		};
		self.focus_handle.focus(window, cx);
		cx.notify();
	}

	pub fn close_method_picker(&mut self, cx: &mut Context<Self>) {
		self.method_picker = None;
		cx.notify();
	}

	pub fn choose_method(&mut self, method: HttpMethod, cx: &mut Context<Self>) {
		self.current_request.set_method(method);
		self.close_method_picker(cx);
	}

	fn handle_method_picker_key(&mut self, keystroke: &Keystroke, highlighted: HttpMethod, cx: &mut Context<Self>) {
		let backward = keystroke.modifiers.shift;
		match (keystroke.key.as_str(), typed_char(keystroke)) {
			("enter", _) => return self.choose_method(highlighted, cx),
			("escape", _) => return self.close_method_picker(cx),
			("tab", _) if backward => self.method_picker = Some(highlighted.previous()),
			("tab" | "down", _) | (_, Some('j')) => self.method_picker = Some(highlighted.next()),
			("up", _) | (_, Some('k')) => self.method_picker = Some(highlighted.previous()),
			_ => return,
		}
		cx.notify();
	}

	pub fn send_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.loading {
			return;
		}

		self.commit_url(window, cx);

		if !self.current_request.is_valid() {
			show_error("URL cannot be empty", window, cx);
			return;
		}

		self.loading = true;

		let request = self.current_request.clone();
		let sent_request = request.clone();
		let http_client = self.http_client.clone();
		let task = self.runtime.spawn(async move {
			http_client.send_request(&request).await.map_err(|error| format!("Request failed: {error}"))
		});

		cx.spawn_in(window, async move |app, cx| {
			let result = task.await.unwrap_or_else(|error| Err(format!("Request failed: {error}")));
			app.update_in(cx, |app, window, cx| app.receive_response(sent_request, result, window, cx)).ok();
		})
		.detach();

		cx.notify();
	}

	pub fn apply_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
		self.settings.apply(window, cx);
		if let Err(error) = self.settings.save(&Settings::default_path()) {
			show_error(format!("Failed to save settings: {error}"), window, cx);
		}
		cx.notify();
	}

	fn run_shortcut(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
		match shortcut {
			Shortcut::ToggleSettings if self.screen == Screen::Settings => self.close_settings(window, cx),
			Shortcut::ToggleSettings => self.open_settings(window, cx),
			Shortcut::ZoomIn => self.settings.zoom_in(),
			Shortcut::ZoomOut => self.settings.zoom_out(),
			Shortcut::ZoomReset => self.settings.reset_zoom(),
		}
		if shortcut != Shortcut::ToggleSettings {
			self.apply_settings(window, cx);
		}
	}

	fn handle_app_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
		match keystroke.key.as_str() {
			"tab" => self.focus_history(window, cx),
			"enter" => self.send_request(window, cx),
			"escape" => self.help_visible = false,
			_ => match typed_char(keystroke) {
				Some('q') => cx.quit(),
				Some(']') => self.request_tab = self.request_tab.next(),
				Some('[') => self.request_tab = self.request_tab.previous(),
				Some('}' | '{') => self.response_tab = self.response_tab.toggle(),
				Some('u') => self.url_editor.update(cx, |editor, cx| editor.activate(window, cx)),
				Some('e') => self.request_editor().clone().update(cx, |editor, cx| editor.activate(window, cx)),
				Some('r') if self.current_entry().is_some_and(|entry| entry.response.is_some()) => {
					self.response_editor().clone().update(cx, |editor, cx| editor.activate(window, cx));
				},
				Some('m') => self.method_picker = Some(self.current_request.method),
				Some('?') => self.help_visible = !self.help_visible,
				_ => return,
			},
		}
		cx.notify();
	}

	fn handle_history_key(
		&mut self,
		keystroke: &Keystroke,
		pending_key: PendingKey,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		match (keystroke.key.as_str(), typed_char(keystroke)) {
			("tab" | "escape", _) => self.focus_handle.focus(window, cx),
			("enter", _) => {
				if let Some(id) = self.current_entry().map(|entry| entry.id.clone()) {
					self.restore_entry(&id, window, cx);
				}
			},
			("down", _) | (_, Some('j')) => self.move_selection(1, window, cx),
			("up", _) | (_, Some('k')) => self.move_selection(-1, window, cx),
			(_, Some('d')) if pending_key == PendingKey::Delete => self.delete_selected_entry(window, cx),
			(_, Some('d')) => self.pending_key = PendingKey::Delete,
			(_, Some('/')) => self.history_filter.update(cx, |filter, cx| filter.focus(window, cx)),
			(_, Some('q')) => cx.quit(),
			_ => return,
		}
		cx.notify();
	}

	fn focus_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		self.history_focus_handle.focus(window, cx);
		if self.selected_entry.is_none() {
			self.selected_entry = self.visible_entries().first().map(|entry| entry.id.clone());
		}
	}

	fn move_selection(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
		let ids: Vec<String> = self.visible_entries().iter().map(|entry| entry.id.clone()).collect();
		let Some(last) = ids.len().checked_sub(1) else {
			return;
		};
		let current = self.selected_entry.as_ref().and_then(|selected| ids.iter().position(|id| id == selected));
		let index = current.map_or(0, |index| index.saturating_add_signed(step).min(last));
		self.select_entry(&ids[index], window, cx);
	}

	fn delete_selected_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let Some(id) = self.selected_entry.clone() else {
			return;
		};
		let ids: Vec<String> = self.visible_entries().iter().map(|entry| entry.id.clone()).collect();
		let position = ids.iter().position(|entry_id| *entry_id == id);

		if let Err(error) = self.history.remove(&id) {
			show_error(format!("Failed to save history: {error}"), window, cx);
		}

		let remaining: Vec<&String> = ids.iter().filter(|entry_id| **entry_id != id).collect();
		self.selected_entry = position
			.and_then(|position| remaining.get(position.min(remaining.len().saturating_sub(1))))
			.map(|id| (*id).clone());
		self.show_response(window, cx);
	}

	fn request_clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		if self.pending_key != PendingKey::ClearHistory {
			self.pending_key = PendingKey::ClearHistory;
			window
				.push_notification(Notification::warning("Press Ctrl-c again to clear history").id::<ClearHistoryNotice>(), cx);
			return;
		}

		self.pending_key = PendingKey::None;
		window.remove_notification::<ClearHistoryNotice>(cx);
		if let Err(error) = self.history.clear() {
			show_error(format!("Failed to save history: {error}"), window, cx);
		}
		self.selected_entry = None;
		self.show_response(window, cx);
		cx.notify();
	}

	fn on_filter_event(
		&mut self,
		filter: &Entity<InputState>,
		event: &InputEvent,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		match event {
			InputEvent::Change => {
				self.filter_text = filter.read(cx).value().to_string();
				self.selected_entry = self.visible_entries().first().map(|entry| entry.id.clone());
				self.show_response(window, cx);
			},
			InputEvent::PressEnter { .. } => self.history_focus_handle.focus(window, cx),
			InputEvent::Focus | InputEvent::Blur => {},
		}
		cx.notify();
	}

	fn on_editor_event(
		&mut self,
		editor: &Entity<VimEditor>,
		event: &VimEditorEvent,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		if matches!(event, VimEditorEvent::Leave) {
			self.focus_handle.focus(window, cx);
			if editor == &self.url_editor {
				self.commit_url(window, cx);
			} else if editor == &self.body_editor {
				self.format_body(window, cx);
			}
		}
		cx.notify();
	}

	fn apply_field(&mut self, field: RequestField, cx: &Context<Self>) {
		match field {
			RequestField::Url => self.current_request.url = self.url_editor.read(cx).text(cx).trim().to_string(),
			RequestField::Headers => self.current_request.headers = parse_key_values(&self.headers_editor.read(cx).text(cx)),
			RequestField::Body => self.current_request.body = self.body_editor.read(cx).text(cx),
			RequestField::Query => self.current_request.queries = parse_key_values(&self.query_editor.read(cx).text(cx)),
		}
	}

	fn commit_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let text = self.url_editor.read(cx).text(cx).lines().collect::<String>();
		let text = text.trim();

		if text.starts_with("curl") {
			match parse_curl(text) {
				Ok(request) => {
					self.current_request = request;
					self.fill_request_editors(window, cx);
				},
				Err(error) => show_error(error.to_string(), window, cx),
			}
		} else if !text.is_empty() {
			self.current_request.set_url(text);
			if self.current_request.url != text {
				let url = self.current_request.url.clone();
				self.url_editor.update(cx, |editor, cx| editor.set_text(&url, None, window, cx));
			}
		}
	}

	fn format_body(&mut self, window: &mut Window, cx: &mut Context<Self>) {
		let body = self.current_request.body.clone();
		if self.current_request.set_body(&body).is_ok() && self.current_request.body != body {
			let formatted = self.current_request.body.clone();
			self.body_editor.update(cx, |editor, cx| editor.set_text(&formatted, None, window, cx));
		}
	}

	fn fill_request_editors(&self, window: &mut Window, cx: &mut Context<Self>) {
		let request = &self.current_request;
		let fields = [
			(&self.url_editor, request.url.clone()),
			(&self.headers_editor, request.formatted_headers()),
			(&self.body_editor, request.body.clone()),
			(&self.query_editor, request.formatted_queries()),
		];
		for (editor, text) in fields {
			editor.update(cx, |editor, cx| editor.set_text(&text, None, window, cx));
		}
	}

	fn receive_response(
		&mut self,
		request: HttpRequest,
		result: RequestResult,
		window: &mut Window,
		cx: &mut Context<Self>,
	) {
		self.loading = false;

		if let Err(error) = self.history.push(HistoryEntry::new(request, result)) {
			show_error(format!("Failed to save history: {error}"), window, cx);
		}

		self.selected_entry = None;
		self.show_response(window, cx);
		cx.notify();
	}

	fn show_response(&self, window: &mut Window, cx: &mut Context<Self>) {
		let response = self.current_entry().and_then(|entry| entry.response.as_ref());
		let (body, language, headers) = response.map_or_else(
			|| (String::new(), "text", String::new()),
			|response| (response_body(response), response_language(response), response.formatted_headers()),
		);
		self.response_body_editor.update(cx, |editor, cx| editor.set_text(&body, Some(language), window, cx));
		self.response_headers_editor.update(cx, |editor, cx| editor.set_text(&headers, None, window, cx));
	}
}

struct ClearHistoryNotice;

fn show_error(message: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
	window.push_notification(Notification::error(message), cx);
}

fn create_editor(
	language: Option<&str>,
	line_numbers: bool,
	readonly: bool,
	window: &mut Window,
	cx: &mut Context<Resto>,
) -> Entity<VimEditor> {
	let state = cx.new(|cx| {
		let state = EditorState::new(window, cx).line_number(line_numbers).folding(line_numbers);
		match language {
			Some(language) => state.language(language.to_string()),
			None => state,
		}
	});
	cx.new(|cx| VimEditor::new(state, readonly, window, cx))
}

fn response_body(response: &HttpResponse) -> String {
	if response.is_json() {
		response.pretty_json().unwrap_or_else(|_| response.body.clone())
	} else {
		response.body.clone()
	}
}

fn response_language(response: &HttpResponse) -> &'static str {
	if response.is_json() {
		"json"
	} else if response.is_xml() {
		"xml"
	} else if response.is_html() {
		"html"
	} else {
		"text"
	}
}
