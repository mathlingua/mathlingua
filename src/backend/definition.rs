use crate::backend::collection::find_collection_root;
use crate::backend::semantic::{DefinitionSite, find_definition};
use crate::events::EventLog;
use crate::frontend::{
    ParsedSourceFile, SourceFileViewMetadata, parse_document, top_level_item_ids,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Resolve the command at byte `offset` within `target_source` (the in-memory
/// buffer of `target`) to its defining top-level item, searching every `.mlg`
/// file in the collection rooted at (or above) `root`.
///
/// The lookup is read-only: unlike a full `check`, it never writes generated
/// `Id:` sections back to disk. Definitions in other files are read from disk;
/// the target file uses `target_source`, so the result reflects unsaved edits
/// to the file being navigated.
pub fn resolve_definition(
    root: &Path,
    target: &Path,
    target_source: &str,
    offset: usize,
) -> Option<DefinitionSite> {
    let (files, _) = load_collection_files(root, target, target_source);
    find_definition(&files, target_source, offset)
}

/// Parse every `.mlg` file in the collection rooted at (or above) `root` into
/// an in-memory document, using `target_source` for `target` so that unsaved
/// edits are reflected. Returns the parsed files and the index of `target`
/// within them.
///
/// Reading is read-only: unlike a full `check`, nothing is written back to
/// disk. Other files are read from disk; the target uses `target_source`. The
/// target may be outside `root` (or a not-yet-saved buffer), in which case it is
/// appended so its own headings remain searchable.
pub(crate) fn load_collection_files(
    root: &Path,
    target: &Path,
    target_source: &str,
) -> (Vec<ParsedSourceFile>, usize) {
    let root = find_collection_root(root).unwrap_or_else(|| root.to_path_buf());
    let target_key = canonical(target);

    let mut files = Vec::new();
    let mut target_index = None;
    for path in mlg_files(&root) {
        if canonical(&path) == target_key {
            target_index = Some(files.len());
            files.push(parse_in_memory(&path, target_source));
        } else if let Ok(source) = fs::read_to_string(&path) {
            files.push(parse_in_memory(&path, &source));
        }
    }

    let target_index = target_index.unwrap_or_else(|| {
        files.push(parse_in_memory(target, target_source));
        files.len() - 1
    });

    (files, target_index)
}

/// Cached parsed `.mlg` file keyed by `(mtime, byte_len)` so repeated LSP
/// go-to-definition and rename requests skip re-reading and re-parsing
/// unchanged files on disk.
#[derive(Clone)]
pub(crate) struct CachedParsedFile {
    mtime: Option<SystemTime>,
    len: u64,
    parsed: ParsedSourceFile,
}

/// Like [`load_collection_files`], reusing `cache` for files whose disk
/// metadata `(mtime, len)` has not changed since the previous lookup.
pub(crate) fn load_collection_files_cached(
    root: &Path,
    target: &Path,
    target_source: &str,
    cache: &mut HashMap<PathBuf, CachedParsedFile>,
) -> (Vec<ParsedSourceFile>, usize) {
    let root = find_collection_root(root).unwrap_or_else(|| root.to_path_buf());
    let target_key = canonical(target);

    let mut files = Vec::new();
    let mut target_index = None;
    for path in mlg_files(&root) {
        if canonical(&path) == target_key {
            target_index = Some(files.len());
            files.push(parse_in_memory(&path, target_source));
            continue;
        }
        let meta = fs::metadata(&path).ok();
        let mtime = meta.as_ref().and_then(|m| m.modified().ok());
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        if let Some(entry) = cache.get(&path)
            && entry.mtime == mtime
            && entry.len == len
            && mtime.is_some()
        {
            files.push(entry.parsed.clone());
        } else if let Ok(source) = fs::read_to_string(&path) {
            let parsed = parse_in_memory(&path, &source);
            cache.insert(
                path,
                CachedParsedFile {
                    mtime,
                    len,
                    parsed: parsed.clone(),
                },
            );
            files.push(parsed);
        }
    }

    let target_index = target_index.unwrap_or_else(|| {
        files.push(parse_in_memory(target, target_source));
        files.len() - 1
    });

    (files, target_index)
}

// =============================================================================

pub(crate) fn parse_in_memory(path: &Path, source: &str) -> ParsedSourceFile {
    let mut event_log = EventLog::new();
    ParsedSourceFile {
        path: path.to_path_buf(),
        source: source.to_string(),
        document: parse_document(source, &mut event_log),
        item_ids: top_level_item_ids(source),
        view_metadata: SourceFileViewMetadata::default(),
    }
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Every `.mlg` file under `root`, skipping hidden directories (e.g. `.git`).
fn mlg_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_mlg_files(root, &mut files);
    files
}

fn collect_mlg_files(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            let hidden = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with('.'));
            if !hidden {
                collect_mlg_files(&path, files);
            }
        } else if file_type.is_file() && is_mlg(&path) {
            files.push(path);
        }
    }
}

fn is_mlg(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mlg"))
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempProject {
        root: PathBuf,
    }

    impl TempProject {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir()
                .join(format!("mlg-definition-test-{}-{id}", std::process::id()));
            fs::create_dir_all(root.join("content")).unwrap();
            fs::write(root.join("mlg.json"), "{}\n").unwrap();
            Self { root }
        }

        fn write(&self, name: &str, contents: &str) -> PathBuf {
            let path = self.root.join("content").join(name);
            fs::write(&path, contents).unwrap();
            path
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn resolves_across_files_on_disk() {
        let project = TempProject::new();
        project.write(
            "axioms.mlg",
            "[\\set]\nDeclares: S\nId: \"11111111-1111-4111-8111-111111111111\"\n",
        );
        let usage = "Theorem:\nthen: x is \\set\nId: \"22222222-2222-4222-8222-222222222222\"\n";
        let usage_path = project.write("thm.mlg", usage);

        let offset = usage.find("\\set").unwrap() + 2;
        let site = resolve_definition(&project.root, &usage_path, usage, offset)
            .expect("resolves across files on disk");

        assert_eq!(site.path.file_name().unwrap(), "axioms.mlg");
        assert_eq!(site.row, 0);
        assert_eq!(site.column, 1);
    }

    #[test]
    fn uses_buffer_text_for_the_target_over_disk() {
        // The definition exists only in the unsaved buffer, not on disk.
        let project = TempProject::new();
        let path = project.write("a.mlg", "Text: \"placeholder\"\nId: \"x\"\n");
        let buffer = "[\\gadget]\nDeclares: g\nId: \"a\"\n\nTheorem:\nthen: \\gadget\nId: \"b\"\n";

        let offset = buffer.rfind("\\gadget").unwrap() + 3;
        let site = resolve_definition(&project.root, &path, buffer, offset)
            .expect("resolves against the in-memory buffer");

        assert_eq!(site.path.file_name().unwrap(), "a.mlg");
        assert_eq!(site.row, 0);
    }
}
