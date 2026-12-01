use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

use crate::utils::format_key_values::format_key_values;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HttpMethod {
	Get,
	Post,
	Put,
	Delete,
	Patch,
	Head,
	Options,
}

impl std::str::FromStr for HttpMethod {
	type Err = String;

	fn from_str(s: &str) -> anyhow::Result<Self, Self::Err> {
		match s.to_uppercase().as_str() {
			"GET" => Ok(Self::Get),
			"POST" => Ok(Self::Post),
			"PUT" => Ok(Self::Put),
			"PATCH" => Ok(Self::Patch),
			"DELETE" => Ok(Self::Delete),
			"HEAD" => Ok(Self::Head),
			"OPTIONS" => Ok(Self::Options),
			_ => Err(format!("Unknown HTTP method: {s}")),
		}
	}
}

impl HttpMethod {
	pub const ALL: [Self; 7] = [Self::Get, Self::Post, Self::Put, Self::Patch, Self::Delete, Self::Head, Self::Options];

	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Get => "GET",
			Self::Post => "POST",
			Self::Put => "PUT",
			Self::Patch => "PATCH",
			Self::Delete => "DELETE",
			Self::Head => "HEAD",
			Self::Options => "OPTIONS",
		}
	}

	pub const fn next(self) -> Self {
		match self {
			Self::Get => Self::Post,
			Self::Post => Self::Put,
			Self::Put => Self::Patch,
			Self::Patch => Self::Delete,
			Self::Delete => Self::Head,
			Self::Head => Self::Options,
			Self::Options => Self::Get,
		}
	}

	pub const fn previous(self) -> Self {
		match self {
			Self::Get => Self::Options,
			Self::Post => Self::Get,
			Self::Put => Self::Post,
			Self::Patch => Self::Put,
			Self::Delete => Self::Patch,
			Self::Head => Self::Delete,
			Self::Options => Self::Head,
		}
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpRequest {
	pub id: String,
	pub method: HttpMethod,
	pub url: String,
	pub headers: HashMap<String, String>,
	pub queries: HashMap<String, String>,
	pub body: String,
	pub created_at: chrono::DateTime<chrono::Utc>,
}

impl HttpRequest {
	pub fn new() -> Self {
		Self {
			id: Uuid::new_v4().to_string(),
			method: HttpMethod::Get,
			url: String::new(),
			headers: HashMap::new(),
			queries: HashMap::new(),
			body: String::new(),
			created_at: chrono::Utc::now(),
		}
	}

	pub fn set_url(&mut self, url: &str) {
		if url.starts_with("http") {
			self.url = String::from(url);
		} else {
			self.url = format!("https://{url}");
		}
	}

	pub const fn set_method(&mut self, method: HttpMethod) {
		self.method = method;
	}

	pub fn add_header(&mut self, key: String, value: String) {
		self.headers.insert(key, value);
	}

	pub fn add_query(&mut self, key: String, value: String) {
		self.queries.insert(key, value);
	}

	pub fn set_body(&mut self, body: &str) -> anyhow::Result<()> {
		let json_value: serde_json::Value = serde_json::from_str(body)?;
		self.body = serde_json::to_string_pretty(&json_value)?;
		Ok(())
	}

	pub fn is_valid(&self) -> bool {
		!self.url.is_empty() && self.url.starts_with("http")
	}

	pub const fn has_body(&self) -> bool {
		matches!(self.method, HttpMethod::Post | HttpMethod::Put | HttpMethod::Patch)
	}

	pub fn formatted_headers(&self) -> String {
		format_key_values(&self.headers)
	}

	pub fn formatted_queries(&self) -> String {
		format_key_values(&self.queries)
	}
}

impl Default for HttpRequest {
	fn default() -> Self {
		Self::new()
	}
}
