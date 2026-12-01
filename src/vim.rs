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
	register: Register,
}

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
		self.pending_g = false;
		if self.mode != Mode::Insert {
			self.mode = Mode::Normal;
			self.cursor = clamp_normal(text, self.cursor);
		}
	}

	pub fn set_mode(&mut self, text: &str, mode: Mode) {
		self.mode = mode;
		self.pending_g = false;
		if mode == Mode::Normal {
			self.cursor = clamp_normal(text, self.cursor);
		}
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

		if let Some(motion) = self.motion(character, text, false) {
			self.cursor = clamp_normal(text, motion.target);
			return Vec::new();
		}

		if view.readonly && is_editing_command(character) {
			return Vec::new();
		}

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
				let region = Region { range: self.cursor..block_end(text, self.cursor), linewise: false };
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
			'p' => return self.paste(text, view),
			'u' => return vec![Effect::Undo],
			'v' => self.enter_visual(Mode::Visual),
			'V' => self.enter_visual(Mode::VisualLine),
			_ => {
				if let Some(operator) = Operator::from_char(character)
					&& (operator == Operator::Yank || !view.readonly)
				{
					self.mode = Mode::Operator(operator);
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

		if let Some(motion) = self.motion(character, text, false) {
			self.cursor = clamp_normal(text, motion.target);
			return Vec::new();
		}

		match character {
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

		if character == operator.as_char() {
			let range = line_start(text, self.cursor)..line_end(text, self.cursor);
			return self.apply_operator(operator, Region { range, linewise: true }, text);
		}

		let starts_on_word = text[self.cursor..].chars().next().is_some_and(|character| !character.is_whitespace());
		let motion_character =
			if operator == Operator::Change && character == 'w' && starts_on_word { 'e' } else { character };

		let Some(motion) = self.motion(motion_character, text, true) else {
			if !self.pending_g {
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

	fn motion(&mut self, character: char, text: &str, operator: bool) -> Option<Motion> {
		let pending_g = std::mem::take(&mut self.pending_g);
		let cursor = self.cursor;

		let (target, kind) = match character {
			'j' => (self.vertical(text, 1, operator)?, MotionKind::Linewise),
			'k' => (self.vertical(text, -1, operator)?, MotionKind::Linewise),
			'h' => {
				let target = if cursor > line_start(text, cursor) { previous_char(text, cursor) } else { cursor };
				(target, MotionKind::Exclusive)
			},
			'l' => {
				let next = next_char(text, cursor).min(line_end(text, cursor));
				let target = if operator || next < line_end(text, cursor) { next } else { cursor };
				(target, MotionKind::Exclusive)
			},
			'w' => {
				let target = next_word_start(text, cursor);
				let end = line_end(text, cursor);
				let target = if operator && target > end && cursor < end { end } else { target };
				(target, MotionKind::Exclusive)
			},
			'e' => (word_end(text, cursor), MotionKind::Inclusive),
			'b' => (previous_word_start(text, cursor), MotionKind::Exclusive),
			'0' => (line_start(text, cursor), MotionKind::Exclusive),
			'$' => {
				let target = if operator { line_end(text, cursor) } else { last_char(text, cursor) };
				(target, MotionKind::Exclusive)
			},
			'G' => (first_non_blank(text, text.len()), MotionKind::Linewise),
			'g' if pending_g => (first_non_blank(text, 0), MotionKind::Linewise),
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

	fn paste(&mut self, text: &str, view: &View) -> Vec<Effect> {
		let register = if self.register.text.is_empty() {
			Register { text: view.clipboard.clone().unwrap_or_default(), linewise: false }
		} else {
			self.register.clone()
		};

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

	const fn enter_visual(&mut self, mode: Mode) {
		self.anchor = self.cursor;
		self.mode = mode;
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
}
