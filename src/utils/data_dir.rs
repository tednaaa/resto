use std::path::PathBuf;

use directories::ProjectDirs;

pub fn data_dir() -> PathBuf {
	ProjectDirs::from("", "", env!("CARGO_PKG_NAME")).map_or_else(
		|| std::env::temp_dir().join(env!("CARGO_PKG_NAME")),
		|directories| directories.data_dir().to_path_buf(),
	)
}
