use sermocino_core::paths::{AppPaths, Profile};

#[test]
fn db_names_per_profile() {
    let root = tempfile::tempdir().unwrap();
    let paths = AppPaths::under(root.path());

    assert!(
        paths
            .db_path(Profile::Real)
            .ends_with(std::path::Path::new("data").join("sermocino.db"))
    );
    assert!(
        paths
            .db_path(Profile::Test)
            .ends_with(std::path::Path::new("data").join("sermocino-test.db"))
    );
}

#[test]
fn ensure_dirs_creates_all() {
    let root = tempfile::tempdir().unwrap();
    let paths = AppPaths::under(root.path());

    paths.ensure_dirs().unwrap();

    assert!(paths.data_dir.is_dir());
    assert!(paths.sounds_dir().is_dir());
    assert!(paths.backups_dir().is_dir());
    assert!(paths.logs_dir.is_dir());
}

#[test]
fn unicode_and_spaces() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("José Ñ dir");
    let paths = AppPaths::under(&root);

    paths.ensure_dirs().unwrap();

    assert!(paths.data_dir.is_dir());
    assert!(!paths.db_path(Profile::Real).exists());
}
