use std::fs;
use std::path::{Path, PathBuf};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Keystroke, Window, px};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::utils::app_dirs::config_dir;

pub const DEFAULT_ZOOM: u16 = 100;
pub const MIN_ZOOM: u16 = 50;
pub const MAX_ZOOM: u16 = 200;
const ZOOM_STEP: u16 = 10;
const INTERFACE_FONT_SIZE: f32 = 16.;
const EDITOR_FONT_SIZE: f32 = 13.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
	#[default]
	System,
	Light,
	Dark,
}

impl ThemePreference {
	pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

	pub const fn label(self) -> &'static str {
		match self {
			Self::System => "System",
			Self::Light => "Light",
			Self::Dark => "Dark",
		}
	}

	pub const fn next(self) -> Self {
		match self {
			Self::System => Self::Light,
			Self::Light => Self::Dark,
			Self::Dark => Self::System,
		}
	}

	pub const fn previous(self) -> Self {
		match self {
			Self::System => Self::Dark,
			Self::Light => Self::System,
			Self::Dark => Self::Light,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
	ToggleSettings,
	ZoomIn,
	ZoomOut,
	ZoomReset,
}

impl Shortcut {
	pub fn from_keystroke(keystroke: &Keystroke) -> Option<Self> {
		let modifiers = &keystroke.modifiers;
		if !modifiers.control || modifiers.alt || modifiers.platform {
			return None;
		}
		match keystroke.key.as_str() {
			"," => Some(Self::ToggleSettings),
			"=" | "+" => Some(Self::ZoomIn),
			"-" => Some(Self::ZoomOut),
			"0" => Some(Self::ZoomReset),
			_ => None,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Settings {
	pub theme: ThemePreference,
	pub interface_font: Option<String>,
	pub editor_font: Option<String>,
	pub zoom: u16,
}

impl Default for Settings {
	fn default() -> Self {
		Self { theme: ThemePreference::System, interface_font: None, editor_font: None, zoom: DEFAULT_ZOOM }
	}
}

impl Settings {
	pub fn default_path() -> PathBuf {
		config_dir().join("settings.json")
	}

	pub fn load(path: &Path) -> Self {
		fs::read_to_string(path).map_or_else(|_| Self::default(), |content| Self::parse(&content))
	}

	pub fn save(&self, path: &Path) -> anyhow::Result<()> {
		if let Some(parent) = path.parent() {
			fs::create_dir_all(parent)?;
		}
		fs::write(path, serde_json::to_string_pretty(self)?)?;
		Ok(())
	}

	pub fn zoom_in(&mut self) {
		self.set_zoom(self.zoom.saturating_add(ZOOM_STEP));
	}

	pub fn zoom_out(&mut self) {
		self.set_zoom(self.zoom.saturating_sub(ZOOM_STEP));
	}

	pub const fn reset_zoom(&mut self) {
		self.zoom = DEFAULT_ZOOM;
	}

	pub fn apply(&self, window: &mut Window, cx: &mut App) {
		let mode = match self.theme {
			ThemePreference::System => ThemeMode::from(window.appearance()),
			ThemePreference::Light => ThemeMode::Light,
			ThemePreference::Dark => ThemeMode::Dark,
		};
		Theme::change(mode, Some(window), cx);

		let defaults = Theme::default();
		let scale = f32::from(self.zoom) / f32::from(DEFAULT_ZOOM);
		Theme::update(cx, |theme| {
			theme.font_family = self.interface_font.clone().map_or(defaults.font_family, Into::into);
			theme.mono_font_family = self.editor_font.clone().map_or(defaults.mono_font_family, Into::into);
			theme.font_size = px(INTERFACE_FONT_SIZE * scale);
			theme.mono_font_size = px(EDITOR_FONT_SIZE * scale);
		});
	}

	fn parse(content: &str) -> Self {
		let defaults = Self::default();
		let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(content) else {
			tracing::warn!("ignoring unreadable settings file");
			return defaults;
		};

		let mut settings = Self {
			theme: field(&fields, "theme").unwrap_or(defaults.theme),
			interface_font: field(&fields, "interface_font").unwrap_or(defaults.interface_font),
			editor_font: field(&fields, "editor_font").unwrap_or(defaults.editor_font),
			zoom: defaults.zoom,
		};
		if let Some(zoom) = field(&fields, "zoom") {
			settings.set_zoom(zoom);
		}
		settings
	}

	fn set_zoom(&mut self, zoom: u16) {
		self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
	}
}

fn field<T: DeserializeOwned>(fields: &Map<String, Value>, key: &str) -> Option<T> {
	let value = fields.get(key)?;
	serde_json::from_value(value.clone()).inspect_err(|error| tracing::warn!("ignoring setting {key}: {error}")).ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn invalid_setting_falls_back_without_losing_the_others() {
		let settings = Settings::parse(r#"{"theme": "blue", "editor_font": "Iosevka", "zoom": 1000, "unknown": 1}"#);

		let expected = Settings {
			theme: ThemePreference::System,
			interface_font: None,
			editor_font: Some("Iosevka".to_string()),
			zoom: MAX_ZOOM,
		};
		assert_eq!(settings, expected);
	}

	#[test]
	fn zoom_stops_at_bounds() {
		let mut settings = Settings { zoom: MIN_ZOOM + 5, ..Settings::default() };

		settings.zoom_out();
		settings.zoom_out();

		assert_eq!(settings.zoom, MIN_ZOOM);
	}

	#[test]
	fn saved_settings_load_back() {
		let path = std::env::temp_dir().join(format!("resto-settings-{}.json", uuid::Uuid::new_v4()));
		let settings = Settings {
			theme: ThemePreference::Dark,
			interface_font: Some("Inter".to_string()),
			editor_font: None,
			zoom: 130,
		};

		settings.save(&path).unwrap();

		assert_eq!(Settings::load(&path), settings);
		fs::remove_file(path).unwrap();
	}
}
