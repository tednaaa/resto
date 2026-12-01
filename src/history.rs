use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

use crate::request::HttpRequest;
use crate::response::HttpResponse;

pub const MAX_ENTRIES: usize = 500;
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
	pub id: String,
	pub created_at: DateTime<Utc>,
	pub request: HttpRequest,
	#[serde(default)]
	pub response: Option<HttpResponse>,
	#[serde(default)]
	pub error: Option<String>,
	#[serde(default)]
	pub body_truncated: bool,
}

impl HistoryEntry {
	pub fn new(request: HttpRequest, result: Result<HttpResponse, String>) -> Self {
		let (response, error) = match result {
			Ok(response) => (Some(response), None),
			Err(error) => (None, Some(error)),
		};
		Self {
			id: uuid::Uuid::new_v4().to_string(),
			created_at: Utc::now(),
			request,
			response,
			error,
			body_truncated: false,
		}
	}

	fn truncate_body(&mut self, max_bytes: usize) {
		let Some(response) = &mut self.response else {
			return;
		};
		if response.body.len() <= max_bytes {
			return;
		}
		let mut end = max_bytes;
		while !response.body.is_char_boundary(end) {
			end -= 1;
		}
		response.body.truncate(end);
		self.body_truncated = true;
	}
}

pub struct History {
	path: PathBuf,
	max_entries: usize,
	entries: Vec<HistoryEntry>,
}

impl History {
	pub fn load_default() -> Self {
		let path = ProjectDirs::from("", "", env!("CARGO_PKG_NAME")).map_or_else(
			|| PathBuf::from(".").join(".data").join("history.jsonl"),
			|directories| directories.data_dir().join("history.jsonl"),
		);
		Self::load(path, MAX_ENTRIES)
	}

	pub fn load(path: PathBuf, max_entries: usize) -> Self {
		let content = fs::read_to_string(&path).unwrap_or_default();
		let mut entries: Vec<HistoryEntry> = content
			.lines()
			.filter(|line| !line.trim().is_empty())
			.filter_map(|line| {
				serde_json::from_str(line).inspect_err(|error| tracing::warn!("skipping broken history line: {error}")).ok()
			})
			.collect();

		let overflow = entries.len().saturating_sub(max_entries);
		entries.drain(..overflow);

		Self { path, max_entries, entries }
	}

	pub fn entries(&self) -> &[HistoryEntry] {
		&self.entries
	}

	pub fn get(&self, id: &str) -> Option<&HistoryEntry> {
		self.entries.iter().find(|entry| entry.id == id)
	}

	pub fn newest_first(&self, query: &str) -> Vec<&HistoryEntry> {
		let query = query.trim().to_lowercase();
		self.entries.iter().rev().filter(|entry| entry.request.url.to_lowercase().contains(&query)).collect()
	}

	pub fn push(&mut self, mut entry: HistoryEntry) -> anyhow::Result<()> {
		entry.truncate_body(MAX_BODY_BYTES);
		let line = serde_json::to_string(&entry)?;
		self.entries.push(entry);

		if self.entries.len() > self.max_entries {
			let overflow = self.entries.len() - self.max_entries;
			self.entries.drain(..overflow);
			return self.save();
		}

		ensure_parent(&self.path)?;
		let mut file = OpenOptions::new().create(true).append(true).open(&self.path)?;
		writeln!(file, "{line}")?;
		Ok(())
	}

	pub fn remove(&mut self, id: &str) -> anyhow::Result<()> {
		self.entries.retain(|entry| entry.id != id);
		self.save()
	}

	pub fn clear(&mut self) -> anyhow::Result<()> {
		self.entries.clear();
		self.save()
	}

	fn save(&self) -> anyhow::Result<()> {
		ensure_parent(&self.path)?;
		let mut content = String::new();
		for entry in &self.entries {
			content.push_str(&serde_json::to_string(entry)?);
			content.push('\n');
		}
		fs::write(&self.path, content)?;
		Ok(())
	}
}

fn ensure_parent(path: &Path) -> anyhow::Result<()> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent)?;
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;
	use std::time::Duration;

	use super::*;

	fn temporary_path() -> PathBuf {
		std::env::temp_dir().join(format!("resto-history-{}.jsonl", uuid::Uuid::new_v4()))
	}

	fn entry(url: &str, body: &str) -> HistoryEntry {
		let mut request = HttpRequest::new();
		request.set_url(url);
		let response =
			HttpResponse::new(request.id.clone(), 200, "OK".to_string(), HashMap::new(), body.to_string(), Duration::ZERO);
		HistoryEntry::new(request, Ok(response))
	}

	#[test]
	fn load_skips_broken_lines() {
		let path = temporary_path();
		let first = serde_json::to_string(&entry("a.test", "1")).unwrap();
		let second = serde_json::to_string(&entry("b.test", "2")).unwrap();
		fs::write(&path, format!("{first}\nnot json\n{second}\n")).unwrap();

		let history = History::load(path.clone(), MAX_ENTRIES);

		let urls: Vec<&str> = history.entries().iter().map(|entry| entry.request.url.as_str()).collect();
		assert_eq!(urls, vec!["https://a.test", "https://b.test"]);
		fs::remove_file(path).unwrap();
	}

	#[test]
	fn push_beyond_limit_drops_oldest_on_disk() {
		let path = temporary_path();
		let mut history = History::load(path.clone(), 2);
		for url in ["a.test", "b.test", "c.test"] {
			history.push(entry(url, "")).unwrap();
		}

		let reloaded = History::load(path.clone(), 2);

		let urls: Vec<&str> = reloaded.entries().iter().map(|entry| entry.request.url.as_str()).collect();
		assert_eq!(urls, vec!["https://b.test", "https://c.test"]);
		fs::remove_file(path).unwrap();
	}

	#[test]
	fn large_body_is_truncated_on_character_boundary() {
		let path = temporary_path();
		let mut history = History::load(path.clone(), MAX_ENTRIES);

		history.push(entry("a.test", &"я".repeat(MAX_BODY_BYTES))).unwrap();

		let stored = &history.entries()[0];
		let body = &stored.response.as_ref().unwrap().body;
		assert!(stored.body_truncated);
		assert_eq!(body.len(), MAX_BODY_BYTES);
		fs::remove_file(path).unwrap();
	}

	#[test]
	fn remove_persists_by_id() {
		let path = temporary_path();
		let mut history = History::load(path.clone(), MAX_ENTRIES);
		history.push(entry("a.test", "")).unwrap();
		history.push(entry("b.test", "")).unwrap();
		let removed = history.entries()[0].id.clone();

		history.remove(&removed).unwrap();

		let reloaded = History::load(path.clone(), MAX_ENTRIES);
		let urls: Vec<&str> = reloaded.entries().iter().map(|entry| entry.request.url.as_str()).collect();
		assert_eq!(urls, vec!["https://b.test"]);
		fs::remove_file(path).unwrap();
	}

	#[test]
	fn filter_matches_url_ignoring_case_newest_first() {
		let mut history = History::load(temporary_path(), MAX_ENTRIES);
		history.entries = vec![entry("api.test/Users", ""), entry("api.test/orders", ""), entry("api.test/users/7", "")];

		let urls: Vec<&str> = history.newest_first("USERS").iter().map(|entry| entry.request.url.as_str()).collect();

		assert_eq!(urls, vec!["https://api.test/users/7", "https://api.test/Users"]);
	}
}
