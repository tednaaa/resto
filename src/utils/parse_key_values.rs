use std::collections::HashMap;

pub fn parse_key_values(text: &str) -> HashMap<String, String> {
	text
		.lines()
		.filter_map(|line| line.split_once(':'))
		.map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
		.filter(|(key, value)| !key.is_empty() && !value.is_empty())
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn keeps_colons_inside_value_and_skips_incomplete_lines() {
		let parsed = parse_key_values("Authorization: Bearer a:b\nbroken line\nempty:\n: value\n  Accept :  */*  ");

		let expected = HashMap::from([
			("Authorization".to_string(), "Bearer a:b".to_string()),
			("Accept".to_string(), "*/*".to_string()),
		]);
		assert_eq!(parsed, expected);
	}
}
