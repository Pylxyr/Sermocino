use sermocino_core::logging::{LoggingError, init_logging};

// One test only: the global subscriber can be installed once per process.
#[test]
fn writes_and_flushes() {
    let dir = tempfile::tempdir().unwrap();
    let guard = init_logging(dir.path()).expect("first init succeeds");

    assert!(matches!(
        init_logging(dir.path()),
        Err(LoggingError::AlreadyInitialised)
    ));

    tracing::info!("hello-log");
    drop(guard);

    let files: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("sermocino"))
        })
        .collect();
    assert_eq!(files.len(), 1, "files: {files:?}");
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(text.contains("hello-log"), "log was: {text}");
}
