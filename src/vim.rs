use std::fmt;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
	Yank,
	Delete,
	Change,
}

impl Operator {
	const fn from_char(character: char) -> Option<Self> {
		match character {
			'y' => Some(Self::Yank),
			'd' => Some(Self::Delete),
			'c' => Some(Self::Change),
			_ => None,
		}
	}

	const fn as_char(self) -> char {
		match self {
			Self::Yank => 'y',
			Self::Delete => 'd',
			Self::Change => 'c',
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
	Normal,
	Insert,
	Visual,
	VisualLine,
	Operator(Operator),
}

impl fmt::Display for Mode {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Normal => write!(formatter, "NORMAL"),
			Self::Insert => write!(formatter, "INSERT"),
			Self::Visual => write!(formatter, "VISUAL"),
			Self::VisualLine => write!(formatter, "VISUAL LINE"),
			Self::Operator(operator) => write!(formatter, "OPERATOR({})", operator.as_char()),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
	Char(char),
	Ctrl(char),
	Escape,
	Enter,
	Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
	Edit { range: Range<usize>, text: String },
	Copy(String),
	Undo,
	Redo,
	ScrollLines(i32),
	Leave,
}

#[derive(Debug, Clone, Default)]
pub struct View {
	pub page_lines: usize,
	pub readonly: bool,
	pub clipboard: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Register {
	text: String,
	linewise: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MotionKind {
	Exclusive,
	Inclusive,
	Linewise,
}

#[derive(Debug, Clone, Copy)]
struct Motion {
	target: usize,
	kind: MotionKind,
}

#[derive(Debug, Clone)]
struct Region {
	range: Range<usize>,
	linewise: bool,
}

#[derive(Debug, Clone)]
pub struct Vim {
	mode: Mode,
	cursor: usize,
	anchor: usize,
	preferred_column: Option<usize>,
	pending_g: bool,
	pending_object: Option<ObjectScope>,
	count: Option<usize>,
	operator_count: Option<usize>,
	register: Register,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectScope {
	Inner,
	Around,
}

const MAX_COUNT: usize = 9999;

impl Default for Vim {
	fn default() -> Self {
		Self::new()
	}
}

impl Vim {
	pub const fn new() -> Self {
		Self {
			mode: Mode::Normal,
			cursor: 0,
			anchor: 0,
			preferred_column: None,
			pending_g: false,
			pending_object: None,
			count: None,
			operator_count: None,
			register: Register { text: String::new(), linewise: false },
		}
	}

	pub const fn mode(&self) -> Mode {
		self.mode
	}

	pub const fn leaves_insert(key: Key) -> bool {
		matches!(key, Key::Escape | Key::Ctrl('c' | '['))
	}

	pub fn sync_cursor(&mut self, text: &str, position: usize) {
		self.cursor = position.min(text.len());
		self.preferred_column = None;
		self.clear_pending();
		if self.mode != Mode::Insert {
			self.mode = Mode::Normal;
			self.cursor = clamp_normal(text, self.cursor);
		}
	}

	pub fn set_mode(&mut self, text: &str, mode: Mode) {
		self.mode = mode;
		self.clear_pending();
		if mode == Mode::Normal {
			self.cursor = clamp_normal(text, self.cursor);
		}
	}

	const fn clear_pending(&mut self) {
		self.pending_g = false;
		self.pending_object = None;
		self.count = None;
		self.operator_count = None;
	}

	fn accumulate_count(&mut self, character: char) -> bool {
		let Some(digit) = character.to_digit(10) else {
			return false;
		};
		if digit == 0 && self.count.is_none() {
			return false;
		}
		let digit = usize::try_from(digit).unwrap_or_default();
		self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(digit).min(MAX_COUNT));
		true
	}

	pub fn selection(&self, text: &str) -> Range<usize> {
		match self.mode {
			Mode::Insert => self.cursor..self.cursor,
			Mode::Normal | Mode::Operator(_) => self.cursor..block_end(text, self.cursor),
			Mode::Visual | Mode::VisualLine => self.visual_region(text).range,
		}
	}

	pub const fn is_selection_reversed(&self) -> bool {
		matches!(self.mode, Mode::Visual | Mode::VisualLine) && self.cursor < self.anchor
	}

	pub fn handle_key(&mut self, key: Key, text: &str, view: &View) -> Vec<Effect> {
		match self.mode {
			Mode::Insert => self.handle_insert(key, text),
			Mode::Normal => self.handle_normal(key, text, view),
			Mode::Visual | Mode::VisualLine => self.handle_visual(key, text, view),
			Mode::Operator(operator) => self.handle_operator(operator, key, text),
		}
	}

	fn handle_insert(&mut self, key: Key, text: &str) -> Vec<Effect> {
		if Self::leaves_insert(key) {
			if self.cursor > line_start(text, self.cursor) {
				self.cursor = previous_char(text, self.cursor);
			}
			self.set_mode(text, Mode::Normal);
		}
		Vec::new()
	}

	fn handle_normal(&mut self, key: Key, text: &str, view: &View) -> Vec<Effect> {
		if let Some(effects) = self.handle_scroll(key, text, view) {
			return effects;
		}

		let character = match key {
			Key::Char(character) => character,
			Key::Ctrl('r') if !view.readonly => return vec![Effect::Redo],
			Key::Escape | Key::Enter => return vec![Effect::Leave],
			Key::Ctrl(_) | Key::Other => return Vec::new(),
		};

		if self.accumulate_count(character) {
			return Vec::new();
		}
		let count = self.count.take();

		if let Some(motion) = self.motion(character, text, false, count) {
			self.cursor = clamp_normal(text, motion.target);
			return Vec::new();
		}

		if self.pending_g {
			self.count = count;
			return Vec::new();
		}

		if view.readonly && is_editing_command(character) {
			return Vec::new();
		}

		let repeat = count.unwrap_or(1);

		match character {
			'i' => self.enter_insert(self.cursor),
			'a' => self.enter_insert(block_end(text, self.cursor)),
			'A' => self.enter_insert(line_end(text, self.cursor)),
			'I' => self.enter_insert(first_non_blank(text, self.cursor)),
			'o' => {
				let end = line_end(text, self.cursor);
				self.enter_insert(end + 1);
				return vec![edit(end..end, "\n")];
			},
			'O' => {
				let start = line_start(text, self.cursor);
				self.enter_insert(start);
				return vec![edit(start..start, "\n")];
			},
			'x' => {
				let end = (0..repeat).fold(self.cursor, |position, _| block_end(text, position));
				let region = Region { range: self.cursor..end, linewise: false };
				return self.apply_operator(Operator::Delete, region, text);
			},
			'D' => {
				let region = Region { range: self.cursor..line_end(text, self.cursor), linewise: false };
				return self.apply_operator(Operator::Delete, region, text);
			},
			'C' => {
				let region = Region { range: self.cursor..line_end(text, self.cursor), linewise: false };
				return self.apply_operator(Operator::Change, region, text);
			},
			'p' => return self.paste(text, view, repeat),
			'u' => return vec![Effect::Undo],
			'v' => self.enter_visual(Mode::Visual),
			'V' => self.enter_visual(Mode::VisualLine),
			_ => {
				if let Some(operator) = Operator::from_char(character)
					&& (operator == Operator::Yank || !view.readonly)
				{
					self.mode = Mode::Operator(operator);
					self.operator_count = count;
				}
			},
		}

		Vec::new()
	}

	fn handle_visual(&mut self, key: Key, text: &str, view: &View) -> Vec<Effect> {
		if let Some(effects) = self.handle_scroll(key, text, view) {
			return effects;
		}

		let character = match key {
			Key::Char(character) => character,
			Key::Escape | Key::Ctrl('c' | '[') => {
				self.set_mode(text, Mode::Normal);
				return Vec::new();
			},
			Key::Ctrl(_) | Key::Enter | Key::Other => return Vec::new(),
		};

		if let Some(scope) = self.pending_object.take() {
			if let Some(region) = text_object(text, self.cursor, scope, character) {
				self.select_region(text, &region);
			}
			return Vec::new();
		}

		if self.accumulate_count(character) {
			return Vec::new();
		}
		let count = self.count.take();

		if let Some(motion) = self.motion(character, text, false, count) {
			self.cursor = clamp_normal(text, motion.target);
			return Vec::new();
		}

		if self.pending_g {
			self.count = count;
			return Vec::new();
		}

		match character {
			'i' => self.pending_object = Some(ObjectScope::Inner),
			'a' => self.pending_object = Some(ObjectScope::Around),
			'v' if self.mode == Mode::Visual => self.set_mode(text, Mode::Normal),
			'V' if self.mode == Mode::VisualLine => self.set_mode(text, Mode::Normal),
			'v' => self.mode = Mode::Visual,
			'V' => self.mode = Mode::VisualLine,
			_ => {
				if let Some(operator) = Operator::from_char(character)
					&& (operator == Operator::Yank || !view.readonly)
				{
					let region = self.visual_region(text);
					return self.apply_operator(operator, region, text);
				}
			},
		}

		Vec::new()
	}

	fn handle_operator(&mut self, operator: Operator, key: Key, text: &str) -> Vec<Effect> {
		let Key::Char(character) = key else {
			self.set_mode(text, Mode::Normal);
			return Vec::new();
		};

		if let Some(scope) = self.pending_object.take() {
			if let Some(region) = text_object(text, self.cursor, scope, character) {
				return self.apply_operator(operator, region, text);
			}
			self.set_mode(text, Mode::Normal);
			return Vec::new();
		}

		if self.accumulate_count(character) {
			return Vec::new();
		}

		let count = match (self.operator_count, self.count.take()) {
			(None, None) => None,
			(operator_count, motion_count) => Some(operator_count.unwrap_or(1).saturating_mul(motion_count.unwrap_or(1))),
		};

		if character == operator.as_char() {
			let last_line = (1..count.unwrap_or(1)).fold(self.cursor, |position, _| {
				let end = line_end(text, position);
				if end < text.len() { end + 1 } else { position }
			});
			let range = line_start(text, self.cursor)..line_end(text, last_line);
			return self.apply_operator(operator, Region { range, linewise: true }, text);
		}

		if matches!(character, 'i' | 'a') {
			self.pending_object = Some(if character == 'i' { ObjectScope::Inner } else { ObjectScope::Around });
			self.count = count;
			self.operator_count = None;
			return Vec::new();
		}

		let starts_on_word = text[self.cursor..].chars().next().is_some_and(|character| !character.is_whitespace());
		let motion_character =
			if operator == Operator::Change && character == 'w' && starts_on_word { 'e' } else { character };

		let Some(motion) = self.motion(motion_character, text, true, count) else {
			if self.pending_g {
				self.count = count;
				self.operator_count = None;
			} else {
				self.set_mode(text, Mode::Normal);
			}
			return Vec::new();
		};

		let region = self.motion_region(motion, text);
		self.apply_operator(operator, region, text)
	}

	fn handle_scroll(&mut self, key: Key, text: &str, view: &View) -> Option<Vec<Effect>> {
		let page = isize::try_from(view.page_lines.max(2)).unwrap_or(isize::MAX);
		let lines = match key {
			Key::Ctrl('e') => return Some(vec![Effect::ScrollLines(1)]),
			Key::Ctrl('y') => return Some(vec![Effect::ScrollLines(-1)]),
			Key::Ctrl('d') => page / 2,
			Key::Ctrl('u') => -page / 2,
			Key::Ctrl('f') => page,
			Key::Ctrl('b') => -page,
			_ => return None,
		};

		if let Some(target) = self.vertical(text, lines, false) {
			self.cursor = target;
		}

		Some(Vec::new())
	}

	fn motion(&mut self, character: char, text: &str, operator: bool, count: Option<usize>) -> Option<Motion> {
		let pending_g = std::mem::take(&mut self.pending_g);
		let cursor = self.cursor;
		let repeat = count.unwrap_or(1);
		let lines = isize::try_from(repeat).unwrap_or(isize::MAX);
		let advance = |position| step(character, text, position, operator);

		let (target, kind) = match character {
			'j' => (self.vertical(text, lines, operator)?, MotionKind::Linewise),
			'k' => (self.vertical(text, -lines, operator)?, MotionKind::Linewise),
			'h' | 'l' | 'e' | 'b' => {
				let kind = if character == 'e' { MotionKind::Inclusive } else { MotionKind::Exclusive };
				((0..repeat).fold(cursor, |position, _| advance(position)), kind)
			},
			'w' => {
				let before_last = (1..repeat).fold(cursor, |position, _| next_word_start(text, position));
				(advance(before_last), MotionKind::Exclusive)
			},
			'0' => (line_start(text, cursor), MotionKind::Exclusive),
			'$' => {
				let target = if operator { line_end(text, cursor) } else { last_char(text, cursor) };
				(target, MotionKind::Exclusive)
			},
			'G' => {
				let line = count.map_or_else(|| line_start(text, text.len()), |number| nth_line_start(text, number));
				(first_non_blank(text, line), MotionKind::Linewise)
			},
			'g' if pending_g => (first_non_blank(text, nth_line_start(text, repeat)), MotionKind::Linewise),
			'g' => {
				self.pending_g = true;
				return None;
			},
			_ => return None,
		};

		self.preferred_column = match character {
			'j' | 'k' => self.preferred_column,
			'$' => Some(usize::MAX),
			_ => None,
		};

		Some(Motion { target, kind })
	}

	fn vertical(&mut self, text: &str, lines: isize, operator: bool) -> Option<usize> {
		let column = *self.preferred_column.get_or_insert_with(|| column_of(text, self.cursor));
		let mut start = line_start(text, self.cursor);
		let mut moved = false;

		for _ in 0..lines.unsigned_abs() {
			if lines > 0 {
				let end = line_end(text, start);
				if end >= text.len() {
					break;
				}
				start = end + 1;
			} else {
				if start == 0 {
					break;
				}
				start = line_start(text, start - 1);
			}
			moved = true;
		}

		moved.then(|| offset_at_column(text, start, column, !operator))
	}

	fn motion_region(&self, motion: Motion, text: &str) -> Region {
		let start = self.cursor.min(motion.target);
		let end = self.cursor.max(motion.target);

		match motion.kind {
			MotionKind::Exclusive => Region { range: start..end, linewise: false },
			MotionKind::Inclusive => Region { range: start..next_char(text, end), linewise: false },
			MotionKind::Linewise => Region { range: line_start(text, start)..line_end(text, end), linewise: true },
		}
	}

	fn visual_region(&self, text: &str) -> Region {
		let start = self.anchor.min(self.cursor);
		let end = self.anchor.max(self.cursor);

		if self.mode == Mode::VisualLine {
			Region { range: line_start(text, start)..line_end(text, end), linewise: true }
		} else {
			Region { range: start..block_end(text, end), linewise: false }
		}
	}

	fn apply_operator(&mut self, operator: Operator, region: Region, text: &str) -> Vec<Effect> {
		let Region { range, linewise } = region;
		let mut register_text = text[range.clone()].to_string();
		if linewise {
			register_text.push('\n');
		}
		self.register = Register { text: register_text.clone(), linewise };
		self.preferred_column = None;

		match operator {
			Operator::Yank => {
				let cursor_on_first_line = line_start(text, self.cursor) == line_start(text, range.start);
				self.cursor = if linewise && cursor_on_first_line && self.mode != Mode::VisualLine {
					self.cursor
				} else if linewise {
					first_non_blank(text, range.start)
				} else {
					range.start
				};
				self.set_mode(text, Mode::Normal);
				vec![Effect::Copy(register_text)]
			},
			Operator::Delete if linewise => {
				let deleted = if range.end < text.len() {
					range.start..range.end + 1
				} else if range.start > 0 {
					range.start - 1..range.end
				} else {
					range
				};
				let new_text = apply_edit(text, &deleted, "");
				self.cursor = first_non_blank(&new_text, deleted.start.min(new_text.len()));
				self.set_mode(&new_text, Mode::Normal);
				vec![edit(deleted, "")]
			},
			Operator::Delete => {
				let new_text = apply_edit(text, &range, "");
				self.cursor = range.start;
				self.set_mode(&new_text, Mode::Normal);
				if range.is_empty() { Vec::new() } else { vec![edit(range, "")] }
			},
			Operator::Change => {
				self.enter_insert(range.start);
				if range.is_empty() { Vec::new() } else { vec![edit(range, "")] }
			},
		}
	}

	fn paste(&mut self, text: &str, view: &View, repeat: usize) -> Vec<Effect> {
		let mut register = if self.register.text.is_empty() {
			Register { text: view.clipboard.clone().unwrap_or_default(), linewise: false }
		} else {
			self.register.clone()
		};
		register.text = register.text.repeat(repeat);

		if register.text.is_empty() {
			return Vec::new();
		}

		if register.linewise {
			let end = line_end(text, self.cursor);
			let content = register.text.strip_suffix('\n').unwrap_or(&register.text);
			let inserted = format!("\n{content}");
			let new_text = apply_edit(text, &(end..end), &inserted);
			self.cursor = first_non_blank(&new_text, end + 1);
			return vec![edit(end..end, &inserted)];
		}

		let position = block_end(text, self.cursor);
		let new_text = apply_edit(text, &(position..position), &register.text);
		self.cursor = clamp_normal(&new_text, previous_char(&new_text, position + register.text.len()));
		vec![edit(position..position, &register.text)]
	}

	const fn enter_insert(&mut self, position: usize) {
		self.cursor = position;
		self.mode = Mode::Insert;
		self.preferred_column = None;
	}

	fn select_region(&mut self, text: &str, region: &Region) {
		if region.range.is_empty() {
			return;
		}
		self.anchor = region.range.start;
		if region.linewise {
			self.mode = Mode::VisualLine;
			self.cursor = clamp_normal(text, region.range.end);
		} else {
			self.mode = Mode::Visual;
			self.cursor = previous_char(text, region.range.end);
		}
	}

	const fn enter_visual(&mut self, mode: Mode) {
		self.anchor = self.cursor;
		self.mode = mode;
	}
}

fn step(character: char, text: &str, position: usize, operator: bool) -> usize {
	match character {
		'h' if position > line_start(text, position) => previous_char(text, position),
		'l' => {
			let end = line_end(text, position);
			let next = next_char(text, position).min(end);
			if operator || next < end { next } else { position }
		},
		'w' => {
			let target = next_word_start(text, position);
			let end = line_end(text, position);
			if operator && target > end && position < end { end } else { target }
		},
		'e' => word_end(text, position),
		'b' => previous_word_start(text, position),
		_ => position,
	}
}

fn nth_line_start(text: &str, number: usize) -> usize {
	(1..number.max(1)).fold(0, |start, _| {
		let end = line_end(text, start);
		if end < text.len() { end + 1 } else { start }
	})
}

fn text_object(text: &str, position: usize, scope: ObjectScope, character: char) -> Option<Region> {
	let around = scope == ObjectScope::Around;
	match character {
		'w' => word_object(text, position, around),
		'"' | '\'' | '`' => quote_object(text, position, character, around),
		'{' | '}' | 'B' => bracket_object(text, position, ('{', '}'), around),
		'[' | ']' => bracket_object(text, position, ('[', ']'), around),
		'(' | ')' | 'b' => bracket_object(text, position, ('(', ')'), around),
		'<' | '>' => bracket_object(text, position, ('<', '>'), around),
		_ => None,
	}
}

fn word_object(text: &str, position: usize, around: bool) -> Option<Region> {
	let line_end = line_end(text, position);
	if position >= line_end {
		return None;
	}

	let line_start = line_start(text, position);
	let class = CharClass::of(text[position..].chars().next()?);
	let same_class = |character: char| CharClass::of(character) == class;
	let is_blank = |character: char| character == ' ' || character == '\t';

	let mut start = position;
	while start > line_start && text[..start].chars().next_back().is_some_and(same_class) {
		start = previous_char(text, start);
	}
	let mut end = position;
	while end < line_end && text[end..].chars().next().is_some_and(same_class) {
		end = next_char(text, end);
	}

	if around && class != CharClass::Whitespace {
		let trailing: usize =
			text[end..line_end].chars().take_while(|character| is_blank(*character)).map(char::len_utf8).sum();
		if trailing > 0 {
			end += trailing;
		} else {
			let leading: usize =
				text[line_start..start].chars().rev().take_while(|character| is_blank(*character)).map(char::len_utf8).sum();
			start -= leading;
		}
	}

	Some(Region { range: start..end, linewise: false })
}

fn quote_object(text: &str, position: usize, quote: char, around: bool) -> Option<Region> {
	let start = line_start(text, position);
	let end = line_end(text, position);
	let line = &text[start..end];

	let quotes: Vec<usize> = line
		.char_indices()
		.filter(|(index, character)| {
			let backslashes = line[..*index].chars().rev().take_while(|character| *character == '\\').count();
			*character == quote && backslashes % 2 == 0
		})
		.map(|(index, _)| start + index)
		.collect();

	let (pairs, _) = quotes.as_chunks::<2>();
	let [open, close] = pairs
		.iter()
		.find(|[open, close]| *open <= position && position <= *close)
		.or_else(|| pairs.iter().find(|[open, _]| *open > position))
		.copied()?;

	let range = if around { open..close + quote.len_utf8() } else { open + quote.len_utf8()..close };
	Some(Region { range, linewise: false })
}

fn bracket_object(text: &str, position: usize, (open, close): (char, char), around: bool) -> Option<Region> {
	let open_position = if text[position..].starts_with(open) {
		position
	} else {
		let mut depth = 0_usize;
		let mut found = None;
		for (index, character) in text[..position].char_indices().rev() {
			if character == close {
				depth += 1;
			} else if character == open {
				if depth == 0 {
					found = Some(index);
					break;
				}
				depth -= 1;
			}
		}
		found?
	};

	let mut depth = 0_usize;
	let mut close_position = None;
	for (index, character) in text[open_position + open.len_utf8()..].char_indices() {
		if character == open {
			depth += 1;
		} else if character == close {
			if depth == 0 {
				close_position = Some(open_position + open.len_utf8() + index);
				break;
			}
			depth -= 1;
		}
	}
	let close_position = close_position?;

	if around {
		return Some(Region { range: open_position..close_position + close.len_utf8(), linewise: false });
	}

	let inner_start = open_position + open.len_utf8();
	let close_line_start = line_start(text, close_position);
	let multiline = text[inner_start..].starts_with('\n')
		&& close_line_start > inner_start + 1
		&& text[close_line_start..close_position].trim().is_empty();

	if multiline {
		Some(Region { range: inner_start + 1..close_line_start - 1, linewise: true })
	} else {
		Some(Region { range: inner_start..close_position, linewise: false })
	}
}

const fn is_editing_command(character: char) -> bool {
	matches!(character, 'i' | 'a' | 'A' | 'I' | 'o' | 'O' | 'x' | 'D' | 'C' | 'p' | 'u')
}

fn edit(range: Range<usize>, text: &str) -> Effect {
	Effect::Edit { range, text: text.to_string() }
}

fn apply_edit(text: &str, range: &Range<usize>, replacement: &str) -> String {
	let mut result = text.to_string();
	result.replace_range(range.clone(), replacement);
	result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
	Whitespace,
	Word,
	Punctuation,
}

impl CharClass {
	fn of(character: char) -> Self {
		if character.is_whitespace() {
			Self::Whitespace
		} else if character.is_alphanumeric() || character == '_' {
			Self::Word
		} else {
			Self::Punctuation
		}
	}
}

fn next_char(text: &str, position: usize) -> usize {
	text[position..].chars().next().map_or(position, |character| position + character.len_utf8())
}

fn previous_char(text: &str, position: usize) -> usize {
	text[..position].chars().next_back().map_or(position, |character| position - character.len_utf8())
}

fn line_start(text: &str, position: usize) -> usize {
	text[..position].rfind('\n').map_or(0, |index| index + 1)
}

fn line_end(text: &str, position: usize) -> usize {
	text[position..].find('\n').map_or(text.len(), |index| position + index)
}

fn last_char(text: &str, position: usize) -> usize {
	let start = line_start(text, position);
	let end = line_end(text, position);
	if end > start { previous_char(text, end) } else { start }
}

fn block_end(text: &str, position: usize) -> usize {
	if position < line_end(text, position) { next_char(text, position) } else { position }
}

fn clamp_normal(text: &str, position: usize) -> usize {
	let end = line_end(text, position);
	if position >= end && end > line_start(text, position) { previous_char(text, end) } else { position }
}

fn first_non_blank(text: &str, position: usize) -> usize {
	let start = line_start(text, position);
	let end = line_end(text, position);
	text[start..end]
		.char_indices()
		.find(|(_, character)| !character.is_whitespace())
		.map_or_else(|| last_char(text, start), |(index, _)| start + index)
}

fn column_of(text: &str, position: usize) -> usize {
	text[line_start(text, position)..position].chars().count()
}

fn offset_at_column(text: &str, start: usize, column: usize, clamp_to_last_char: bool) -> usize {
	let end = line_end(text, start);
	let mut position = start;
	for _ in 0..column {
		if position >= end {
			break;
		}
		position = next_char(text, position);
	}
	if clamp_to_last_char { clamp_normal(text, position) } else { position }
}

fn next_word_start(text: &str, position: usize) -> usize {
	let mut characters = text[position..].char_indices().map(|(index, character)| (position + index, character));
	let Some((_, first)) = characters.next() else {
		return text.len();
	};

	let first_class = CharClass::of(first);
	let mut in_first_word = first_class != CharClass::Whitespace;
	let mut previous = first;

	for (index, character) in characters {
		let class = CharClass::of(character);
		if in_first_word {
			if class == first_class {
				previous = character;
				continue;
			}
			in_first_word = false;
		}
		if class != CharClass::Whitespace || (character == '\n' && previous == '\n') {
			return index;
		}
		previous = character;
	}

	text.len()
}

fn word_end(text: &str, position: usize) -> usize {
	let mut characters =
		text[position..].char_indices().map(|(index, character)| (position + index, character)).skip(1).peekable();

	while characters.next_if(|(_, character)| character.is_whitespace()).is_some() {}

	let Some((mut end, first)) = characters.next() else {
		return position;
	};

	let class = CharClass::of(first);
	while let Some((index, _)) = characters.next_if(|(_, character)| CharClass::of(*character) == class) {
		end = index;
	}

	end
}

fn previous_word_start(text: &str, position: usize) -> usize {
	let mut characters = text[..position].char_indices().rev().peekable();

	while let Some(&(index, character)) = characters.peek() {
		if !character.is_whitespace() {
			break;
		}
		if character == '\n' && (index == 0 || text[..index].ends_with('\n')) {
			return index;
		}
		characters.next();
	}

	let Some((mut start, first)) = characters.next() else {
		return 0;
	};

	let class = CharClass::of(first);
	while let Some((index, _)) = characters.next_if(|(_, character)| CharClass::of(*character) == class) {
		start = index;
	}

	start
}

#[cfg(test)]
mod tests {
	use super::*;

	struct Session {
		vim: Vim,
		text: String,
		readonly: bool,
		clipboard: Option<String>,
		copied: Vec<String>,
		effects: Vec<Effect>,
	}

	impl Session {
		fn new(marked: &str) -> Self {
			let cursor = marked.find('|').unwrap();
			let text = marked.replacen('|', "", 1);
			let mut vim = Vim::new();
			vim.sync_cursor(&text, cursor);
			Self { vim, text, readonly: false, clipboard: None, copied: Vec::new(), effects: Vec::new() }
		}

		fn keys(&mut self, keys: &str) -> &mut Self {
			for character in keys.chars() {
				self.key(Key::Char(character));
			}
			self
		}

		fn key(&mut self, key: Key) -> &mut Self {
			let view = View { page_lines: 10, readonly: self.readonly, clipboard: self.clipboard.clone() };
			for effect in self.vim.handle_key(key, &self.text, &view) {
				match effect {
					Effect::Edit { range, text } => self.text.replace_range(range, &text),
					Effect::Copy(text) => self.copied.push(text),
					other => self.effects.push(other),
				}
			}
			self
		}

		fn type_text(&mut self, typed: &str) -> &mut Self {
			assert_eq!(self.vim.mode(), Mode::Insert);
			self.text.insert_str(self.vim.cursor, typed);
			let cursor = self.vim.cursor + typed.len();
			self.vim.sync_cursor(&self.text, cursor);
			self
		}

		fn state(&self) -> String {
			let mut marked = self.text.clone();
			marked.insert(self.vim.cursor, '|');
			marked
		}
	}

	#[test]
	fn w_stops_at_punctuation_and_crosses_lines() {
		let mut session = Session::new("|foo.bar\nbaz");
		assert_eq!(session.keys("w").state(), "foo|.bar\nbaz");
		assert_eq!(session.keys("w").state(), "foo.|bar\nbaz");
		assert_eq!(session.keys("w").state(), "foo.bar\n|baz");
	}

	#[test]
	fn w_stops_on_empty_line() {
		assert_eq!(Session::new("|a\n\nb").keys("w").state(), "a\n|\nb");
	}

	#[test]
	fn e_and_b_respect_word_classes() {
		let mut session = Session::new("foo.ba|r baz");
		assert_eq!(session.keys("e").state(), "foo.bar ba|z");
		assert_eq!(session.keys("b").state(), "foo.bar |baz");
		assert_eq!(session.keys("b").state(), "foo.|bar baz");
	}

	#[test]
	fn motions_step_over_multibyte_characters() {
		let mut session = Session::new("|привет мир");
		assert_eq!(session.keys("w").state(), "привет |мир");
		assert_eq!(session.keys("l").state(), "привет м|ир");
		assert_eq!(session.keys("x").state(), "привет м|р");
		assert_eq!(session.keys("$").state(), "привет м|р");
	}

	#[test]
	fn j_and_k_keep_column_across_shorter_line() {
		let mut session = Session::new("abc|d\nx\nabcd");
		assert_eq!(session.keys("j").state(), "abcd\n|x\nabcd");
		assert_eq!(session.keys("j").state(), "abcd\nx\nabc|d");
		assert_eq!(session.keys("kk").state(), "abc|d\nx\nabcd");
	}

	#[test]
	fn gg_and_g_go_to_first_non_blank() {
		let mut session = Session::new("  a\nb\n|  c");
		assert_eq!(session.keys("gg").state(), "  |a\nb\n  c");
		assert_eq!(session.keys("G").state(), "  a\nb\n  |c");
	}

	#[test]
	fn dd_on_last_line_removes_preceding_newline() {
		assert_eq!(Session::new("one\nt|wo").keys("dd").state(), "|one");
	}

	#[test]
	fn dgg_deletes_up_to_first_line() {
		assert_eq!(Session::new("a\n|b\nc").keys("dgg").state(), "|c");
	}

	#[test]
	fn yy_then_p_pastes_line_below_and_copies_to_clipboard() {
		let mut session = Session::new("|one\ntwo");
		assert_eq!(session.keys("yyp").state(), "one\n|one\ntwo");
		assert_eq!(session.copied, vec!["one\n".to_string()]);
	}

	#[test]
	fn cc_clears_line_and_enters_insert() {
		let mut session = Session::new("a\n|bc\nd");
		assert_eq!(session.keys("cc").state(), "a\n|\nd");
		assert_eq!(session.vim.mode(), Mode::Insert);
	}

	#[test]
	fn de_includes_character_under_cursor() {
		assert_eq!(Session::new("|foo bar").keys("de").state(), "| bar");
	}

	#[test]
	fn dw_on_last_word_stops_at_line_end() {
		assert_eq!(Session::new("a |bc\nd").keys("dw").state(), "a| \nd");
	}

	#[test]
	fn cw_changes_to_word_end() {
		assert_eq!(Session::new("|foo bar").keys("cw").type_text("x").state(), "x| bar");
	}

	#[test]
	fn dw_then_p_pastes_after_cursor() {
		let mut session = Session::new("|ab cd");
		assert_eq!(session.keys("dw").state(), "|cd");
		assert_eq!(session.keys("p").state(), "cab| d");
	}

	#[test]
	fn p_falls_back_to_clipboard_when_register_is_empty() {
		let mut session = Session::new("|a");
		session.clipboard = Some("xy".to_string());
		assert_eq!(session.keys("p").state(), "ax|y");
	}

	#[test]
	fn visual_line_delete_removes_whole_lines() {
		assert_eq!(Session::new("a\n|b\nc\nd").keys("Vjd").state(), "a\n|d");
	}

	#[test]
	fn visual_change_replaces_selection() {
		let mut session = Session::new("|abc def");
		assert_eq!(session.keys("vec").state(), "| def");
		assert_eq!(session.vim.mode(), Mode::Insert);
	}

	#[test]
	fn o_and_capital_o_open_lines() {
		let mut session = Session::new("|a\nb");
		assert_eq!(session.keys("o").state(), "a\n|\nb");
		session.key(Key::Escape);
		assert_eq!(session.keys("O").state(), "a\n|\n\nb");
	}

	#[test]
	fn capital_d_and_c_cut_to_line_end() {
		assert_eq!(Session::new("a|bc\nd").keys("D").state(), "|a\nd");

		let mut session = Session::new("a|bc\nd");
		assert_eq!(session.keys("C").state(), "a|\nd");
		assert_eq!(session.vim.mode(), Mode::Insert);
	}

	#[test]
	fn x_at_line_end_moves_cursor_back() {
		assert_eq!(Session::new("a|b").keys("x").state(), "|a");
	}

	#[test]
	fn escape_from_insert_moves_cursor_back() {
		let mut session = Session::new("|");
		session.keys("i").type_text("ab").key(Key::Escape);
		assert_eq!(session.state(), "a|b");
		assert_eq!(session.vim.mode(), Mode::Normal);
	}

	#[test]
	fn escape_in_normal_leaves_editor() {
		let mut session = Session::new("|a");
		session.key(Key::Escape);
		assert_eq!(session.effects, vec![Effect::Leave]);
	}

	#[test]
	fn unknown_key_cancels_operator() {
		let mut session = Session::new("|ab");
		assert_eq!(session.keys("dzx").state(), "|b");
		assert_eq!(session.vim.mode(), Mode::Normal);
	}

	#[test]
	fn readonly_blocks_edits_but_allows_yank() {
		let mut session = Session::new("|ab");
		session.readonly = true;
		assert_eq!(session.keys("xddi").state(), "|ab");
		assert_eq!(session.vim.mode(), Mode::Normal);
		session.keys("yy");
		assert_eq!(session.copied, vec!["ab\n".to_string()]);
	}

	#[test]
	fn count_on_j_stops_at_last_line() {
		assert_eq!(Session::new("|a\nb\nc").keys("3j").state(), "a\nb\n|c");
	}

	#[test]
	fn count_on_dd_deletes_several_lines() {
		assert_eq!(Session::new("|a\nb\nc").keys("2dd").state(), "|c");
	}

	#[test]
	fn count_on_motion_after_operator_repeats_motion() {
		assert_eq!(Session::new("|a b c").keys("d2w").state(), "|c");
	}

	#[test]
	fn count_on_gg_goes_to_line_number() {
		assert_eq!(Session::new("|a\nb\nc").keys("2gg").state(), "a\n|b\nc");
	}

	#[test]
	fn diw_deletes_word_under_cursor() {
		assert_eq!(Session::new("foo b|ar baz").keys("diw").state(), "foo | baz");
	}

	#[test]
	fn ci_quote_skips_escaped_quote() {
		let mut session = Session::new(r#"{"key": "va|l\"ue"}"#);
		assert_eq!(session.keys("ci\"").type_text("x").state(), r#"{"key": "x|"}"#);
	}

	#[test]
	fn di_brace_clears_inner_lines_of_nested_object() {
		let mut session = Session::new("{\n  \"a\": {\n    \"|b\": 1\n  },\n  \"c\": 2\n}");
		assert_eq!(session.keys("di{").state(), "{\n  \"a\": {\n  |},\n  \"c\": 2\n}");
	}

	#[test]
	fn da_bracket_on_single_line_deletes_brackets() {
		assert_eq!(Session::new("[1, [2, |3]]").keys("da[").state(), "[1, |]");
	}

	#[test]
	fn vi_brace_selects_inner_text() {
		let mut session = Session::new("{a|b}");
		session.keys("vi{y");
		assert_eq!(session.copied, vec!["ab".to_string()]);
	}
}
