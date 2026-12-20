use std::fs;

use sermocino_core::paths::AppPaths;
use sermocino_core::profile::{Profile, read_active, write_active};

fn data_paths(root: &std::path::Path) -> AppPaths {
    let paths = AppPaths::under(root);
    paths.ensure_dirs().unwrap();
    paths
}

#[test]
fn missing_file_means_real() {
    let root = tempfile::tempdir().unwrap();
    let paths = AppPaths::under(root.path());

    assert_eq!(read_active(&paths), Profile::Real);
}

#[test]
fn written_profile_is_read_back() {
    let root = tempfile::tempdir().unwrap();
    let paths = data_paths(root.path());

    write_active(&paths, Profile::Test).unwrap();

    assert_eq!(read_active(&paths), Profile::Test);
    assert_eq!(fs::read_to_string(paths.profile_file()).unwrap(), "test\n");
    assert!(paths.profile_file().ends_with("active-profile"));
    assert!(!paths.data_dir.join("active-profile.tmp").exists());

    // Writing again replaces the file.
    write_active(&paths, Profile::Real).unwrap();
    assert_eq!(read_active(&paths), Profile::Real);
    assert_eq!(fs::read_to_string(paths.profile_file()).unwrap(), "real\n");
}

#[test]
fn unknown_content_means_real() {
    let root = tempfile::tempdir().unwrap();
    let paths = data_paths(root.path());

    fs::write(paths.profile_file(), "staging\n").unwrap();

    assert_eq!(read_active(&paths), Profile::Real);
}

#[test]
fn from_name_is_exact() {
    assert_eq!(Profile::from_name("test"), Some(Profile::Test));
    assert_eq!(Profile::from_name("real"), Some(Profile::Real));
    assert_eq!(Profile::from_name("TEST"), None);
    assert_eq!(Profile::from_name(""), None);
    assert_eq!(Profile::Test.name(), "test");
    assert_eq!(Profile::Real.name(), "real");
}
