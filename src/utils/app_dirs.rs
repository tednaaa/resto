use std::path::PathBuf;

use directories::ProjectDirs;

pub fn data_dir() -> PathBuf {
	project_dirs().map_or_else(fallback_dir, |directories| directories.data_dir().to_path_buf())
}

pub fn config_dir() -> PathBuf {
	project_dirs().map_or_else(fallback_dir, |directories| directories.config_dir().to_path_buf())
}

fn project_dirs() -> Option<ProjectDirs> {
	ProjectDirs::from("", "", env!("CARGO_PKG_NAME"))
}

fn fallback_dir() -> PathBuf {
	std::env::temp_dir().join(env!("CARGO_PKG_NAME"))
}
