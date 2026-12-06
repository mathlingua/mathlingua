use crate::backend::collection::{ensure_collection_ids, find_collection_root};
use crate::events::{EventLog, EventLogListener};
use crate::mlg::util::no_errors_since;
use std::io;
use std::path::Path;

pub struct IdResult {
    pub event_log: EventLog,
    pub successful: bool,
}

/// Generate and insert missing `Id:` sections on top-level items across the
/// collection rooted at (or above) `cwd`.
pub fn id(cwd: &Path, listener: Option<Box<dyn EventLogListener>>) -> IdResult {
    let mut event_log = EventLog::new();
    if let Some(listener) = listener {
        event_log.add_boxed_listener(listener);
    }

    let starting_event_count = event_log.events().len();
    let io_ok = id_in(cwd, &mut event_log).is_ok();
    let successful = io_ok && no_errors_since(&event_log, starting_event_count);

    IdResult {
        event_log,
        successful,
    }
}

// =============================================================================

const ORIGIN: &str = "mlg_id";

fn id_in(cwd: &Path, event_log: &mut EventLog) -> io::Result<()> {
    let start = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let Some(root) = find_collection_root(&start) else {
        event_log.user_error(
            Some(ORIGIN),
            "Could not find an mlg.json; run `mlg id` inside a Mathlingua collection",
        );
        return Err(io::Error::other("no collection root"));
    };

    let updated = ensure_collection_ids(&root, event_log, ORIGIN);
    event_log.user_log(
        Some(ORIGIN),
        match updated {
            0 => "No missing Id sections".to_string(),
            1 => "Inserted Id sections in 1 file".to_string(),
            n => format!("Inserted Id sections in {n} files"),
        },
    );
    Ok(())
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::id;
    use crate::backend::config::default_config_contents;
    use crate::events::Event;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_TEST_DIR_ID: AtomicUsize = AtomicUsize::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let id = NEXT_TEST_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "mlg-id-test-{}-{unique}-{id}",
                std::process::id(),
            ));
            fs::create_dir(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn id_inserts_missing_ids_including_examples_and_prefaces_without_reformatting() {
        let temp_dir = TestDir::new();
        let content = temp_dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        fs::write(temp_dir.path().join("mlg.json"), default_config_contents()).unwrap();

        let file = content.join("items.mlg");
        let original = concat!(
            "Title: \"Hello\"\n\n\n\n",
            "[\\ex]\nExample:\n. \"Sample\"\n",
        );
        fs::write(&file, original).unwrap();

        let preface = content.join("_preface_.mlg");
        fs::write(&preface, "Text: \"Intro\"\n").unwrap();

        let result = id(temp_dir.path(), None);
        assert!(result.successful, "mlg id should succeed");

        let updated_file = fs::read_to_string(&file).unwrap();
        assert_eq!(
            updated_file.matches("Id: \"").count(),
            2,
            "expected Id: on both Title and Example:\n{updated_file}"
        );
        assert!(
            updated_file.contains("\n\n\n\n"),
            "mlg id must not reformat blank lines:\n{updated_file}"
        );

        let updated_preface = fs::read_to_string(&preface).unwrap();
        assert!(
            updated_preface.contains("Id: \""),
            "expected Id: in _preface_.mlg:\n{updated_preface}"
        );

        let second = id(temp_dir.path(), None);
        assert!(second.successful);
        assert_eq!(fs::read_to_string(&file).unwrap(), updated_file);
        assert!(second.event_log.events().iter().any(|event| {
            event
                .as_message()
                .is_some_and(|message| message.message == "No missing Id sections")
        }));
    }

    #[test]
    fn id_errors_outside_a_collection() {
        let temp_dir = TestDir::new();
        let result = id(temp_dir.path(), None);
        assert!(!result.successful);
        assert!(
            result
                .event_log
                .events()
                .iter()
                .filter_map(Event::as_message)
                .any(|message| message.message.contains("mlg.json"))
        );
    }
}
