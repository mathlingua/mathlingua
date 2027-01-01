use crate::backend::collection::{find_collection_root, load_collection_proto_groups};
use crate::backend::view::collection_title;
use crate::events::{EventLog, EventLogListener};
use crate::frontend::TopLevelItem;
use crate::mlg::util::no_errors_since;
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

pub struct InfoResult {
    pub event_log: EventLog,
    pub info_report: Option<InfoReport>,
    pub successful: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoReport {
    pub title: String,
    pub file_count: usize,
    pub total_items: usize,
    pub item_counts: Vec<ItemKindCount>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemKindCount {
    pub kind: String,
    pub count: usize,
}

/// Collect and display high-level statistics for the collection rooted at (or
/// above) `cwd`.
pub fn info(
    cwd: &Path,
    json: bool,
    listener: Option<Box<dyn EventLogListener>>,
) -> InfoResult {
    let mut event_log = EventLog::new();
    if let Some(listener) = listener {
        event_log.add_boxed_listener(listener);
    }

    let starting_event_count = event_log.events().len();
    let report = info_in(cwd, json, &mut event_log);
    let successful = report.is_some() && no_errors_since(&event_log, starting_event_count);

    InfoResult {
        event_log,
        info_report: report,
        successful,
    }
}

pub fn format_info_report(report: &InfoReport) -> String {
    let mut out = format!(
        "Collection  {}\nFiles       {}\nItems       {}\n\nBreakdown",
        report.title, report.file_count, report.total_items,
    );

    if report.item_counts.is_empty() {
        out.push_str("\n  (none)");
        return out;
    }

    let kind_width = report
        .item_counts
        .iter()
        .map(|entry| entry.kind.len())
        .max()
        .unwrap_or(0);
    let count_width = report
        .item_counts
        .iter()
        .map(|entry| entry.count.to_string().len())
        .max()
        .unwrap_or(0);

    for entry in &report.item_counts {
        out.push_str(&format!(
            "\n  {kind:<kind_width$}  {count:>count_width$}",
            kind = entry.kind,
            count = entry.count,
        ));
    }

    out
}

// =============================================================================

const ORIGIN: &str = "mlg_info";

fn info_in(cwd: &Path, json: bool, event_log: &mut EventLog) -> Option<InfoReport> {
    let start = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let Some(root) = find_collection_root(&start) else {
        event_log.user_error(
            Some(ORIGIN),
            "Could not find an mlg.json; run `mlg info` inside a Mathlingua collection",
        );
        return None;
    };

    event_log.system_debug(
        Some(ORIGIN),
        format!("Collecting stats for {}", root.display()),
    );

    let files = load_collection_proto_groups(&root, event_log, ORIGIN);
    let file_count = files.len();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut total_items = 0usize;

    for (_, groups) in &files {
        for group in groups {
            let Some(first_section) = group.sections.first() else {
                continue;
            };
            if TopLevelItem::is_kind_label(&first_section.label) {
                *counts.entry(first_section.label.clone()).or_insert(0) += 1;
                total_items += 1;
            }
        }
    }

    let mut item_counts: Vec<ItemKindCount> = counts
        .into_iter()
        .map(|(kind, count)| ItemKindCount { kind, count })
        .collect();
    item_counts.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.kind.cmp(&right.kind))
    });

    let report = InfoReport {
        title: collection_title(&root),
        file_count,
        total_items,
        item_counts,
    };

    if !json {
        event_log.user_log(Some(ORIGIN), format_info_report(&report));
    }

    Some(report)
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::{InfoReport, ItemKindCount, format_info_report, info};
    use crate::backend::config::default_config_contents;
    use crate::events::{Event, Level, Scope};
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
                "mlg-info-test-{}-{unique}-{id}",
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

    fn write_config(root: &Path, name: &str) {
        let contents = default_config_contents().replace(r#""name": """#, &format!(r#""name": "{name}""#));
        fs::write(root.join("mlg.json"), contents).unwrap();
    }

    fn user_logs(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(Event::as_message)
            .filter(|msg| msg.scope == Scope::User && msg.level == Level::Log)
            .map(|msg| msg.message.clone())
            .collect()
    }

    #[test]
    fn counts_top_level_items_sorted_by_count_then_name() {
        let dir = TestDir::new();
        let content = dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        write_config(dir.path(), "Algebra");

        fs::write(
            content.join("a.mlg"),
            concat!(
                "Title: \"Groups\"\n\n\n",
                "[\\set]\nDeclares: S\n\n\n",
                "[\\a]\nDefines: a is \\set\n\n\n",
                "[\\b]\nDefines: b is \\set\n",
            ),
        )
        .unwrap();
        fs::write(
            content.join("b.mlg"),
            concat!(
                "Theorem:\n. then:\n  . x = x\n\n\n",
                "Axiom:\n. then:\n  . x = x\n\n\n",
                "[\\c]\nDefines: c is \\set\n",
            ),
        )
        .unwrap();

        let result = info(dir.path(), false, None);
        assert!(result.successful, "{:#?}", result.event_log.events());

        let report = result.info_report.expect("report");
        assert_eq!(report.title, "Algebra");
        assert_eq!(report.file_count, 2);
        assert_eq!(report.total_items, 7);
        assert_eq!(
            report.item_counts,
            vec![
                ItemKindCount { kind: "Defines".to_string(), count: 3 },
                ItemKindCount { kind: "Axiom".to_string(), count: 1 },
                ItemKindCount { kind: "Declares".to_string(), count: 1 },
                ItemKindCount { kind: "Theorem".to_string(), count: 1 },
                ItemKindCount { kind: "Title".to_string(), count: 1 },
            ]
        );

        let logs = user_logs(result.event_log.events());
        assert_eq!(
            logs,
            vec![concat!(
                "Collection  Algebra\n",
                "Files       2\n",
                "Items       7\n\n",
                "Breakdown\n",
                "  Defines   3\n",
                "  Axiom     1\n",
                "  Declares  1\n",
                "  Theorem   1\n",
                "  Title     1",
            )]
        );
    }

    #[test]
    fn includes_prefaces_and_hidden_files_without_double_counting() {
        let dir = TestDir::new();
        let content = dir.path().join("content");
        let chapter = content.join("chapter");
        fs::create_dir_all(&chapter).unwrap();
        write_config(dir.path(), "Notes");

        fs::write(content.join("toc"), "chapter\nhidden.mlg -> HIDDEN\n").unwrap();
        fs::write(content.join("_preface_.mlg"), "Text: \"Root intro\"\n").unwrap();
        fs::write(content.join("hidden.mlg"), "Conjecture:\n. then:\n  . P\n").unwrap();
        fs::write(chapter.join("_preface_.mlg"), "Text: \"Chapter intro\"\n").unwrap();
        fs::write(chapter.join("main.mlg"), "Title: \"Main\"\n").unwrap();

        let result = info(&chapter, false, None);
        assert!(result.successful, "{:#?}", result.event_log.events());

        let report = result.info_report.expect("report");
        assert_eq!(report.title, "Notes");
        assert_eq!(report.file_count, 4);
        assert_eq!(report.total_items, 4);
        assert_eq!(
            report.item_counts,
            vec![
                ItemKindCount { kind: "Text".to_string(), count: 2 },
                ItemKindCount { kind: "Conjecture".to_string(), count: 1 },
                ItemKindCount { kind: "Title".to_string(), count: 1 },
            ]
        );
    }

    #[test]
    fn does_not_count_appendix_descriptions_or_fenced_code_as_top_level_items() {
        let dir = TestDir::new();
        let content = dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        write_config(dir.path(), "Docs");

        let source = concat!(
            "[\\set]\n",
            "Declares: S\n",
            "Appendix:\n",
            ". description: \"A set.\"\n\n\n",
            "Text: \"Example:\n",
            "       ```mlg\n",
            "       Defines: X\n",
            "       Theorem:\n",
            "       then:\n",
            "       . P\n",
            "       ```\"\n",
        );
        let file = content.join("doc.mlg");
        fs::write(&file, source).unwrap();

        let result = info(dir.path(), false, None);
        assert!(result.successful, "{:#?}", result.event_log.events());

        let report = result.info_report.expect("report");
        assert_eq!(report.total_items, 2);
        assert_eq!(
            report.item_counts,
            vec![
                ItemKindCount { kind: "Declares".to_string(), count: 1 },
                ItemKindCount { kind: "Text".to_string(), count: 1 },
            ]
        );
        // Must remain strictly read-only (no Ids inserted).
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }

    #[test]
    fn handles_empty_and_comment_only_collections() {
        let dir = TestDir::new();
        let content = dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        write_config(dir.path(), "Empty");

        let result = info(dir.path(), false, None);
        assert!(result.successful);
        let report = result.info_report.expect("report");
        assert_eq!(report.file_count, 0);
        assert_eq!(report.total_items, 0);
        assert!(report.item_counts.is_empty());
        assert_eq!(
            format_info_report(&report),
            "Collection  Empty\nFiles       0\nItems       0\n\nBreakdown\n  (none)"
        );

        fs::write(content.join("notes.mlg"), "-- just a comment\n\n---\n").unwrap();
        let result = info(dir.path(), false, None);
        assert!(result.successful);
        let report = result.info_report.expect("report");
        assert_eq!(report.file_count, 1);
        assert_eq!(report.total_items, 0);
        assert!(report.item_counts.is_empty());
    }

    #[test]
    fn fails_outside_a_collection() {
        let dir = TestDir::new();

        let result = info(dir.path(), false, None);
        assert!(!result.successful);
        assert!(result.info_report.is_none());
        assert!(result.event_log.events().iter().any(|event| {
            event.as_message().is_some_and(|message| {
                message.level == Level::Error && message.message.contains("mlg.json")
            })
        }));
    }

    #[test]
    fn json_mode_suppresses_text_log_and_serializes_cleanly() {
        let dir = TestDir::new();
        let content = dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        write_config(dir.path(), "Sample");
        fs::write(content.join("a.mlg"), "Title: \"Hi\"\n").unwrap();

        let result = info(dir.path(), true, None);
        assert!(result.successful);
        assert!(user_logs(result.event_log.events()).is_empty());

        let report = result.info_report.expect("report");
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "title": "Sample",
                "fileCount": 1,
                "totalItems": 1,
                "itemCounts": [
                    { "kind": "Title", "count": 1 }
                ]
            })
        );
    }

    #[test]
    fn ignores_unrecognized_top_level_labels() {
        let dir = TestDir::new();
        let content = dir.path().join("content");
        fs::create_dir_all(&content).unwrap();
        write_config(dir.path(), "Mixed");
        fs::write(
            content.join("a.mlg"),
            "Title: \"Valid\"\n\n\nNotARealKind: \"Ignored\"\n",
        )
        .unwrap();

        let result = info(dir.path(), false, None);
        assert!(result.successful);
        let report = result.info_report.expect("report");
        assert_eq!(report.total_items, 1);
        assert_eq!(
            report.item_counts,
            vec![ItemKindCount {
                kind: "Title".to_string(),
                count: 1
            }]
        );
    }

    #[test]
    fn aligns_multi_digit_counts_right() {
        let report = InfoReport {
            title: "Big".to_string(),
            file_count: 12,
            total_items: 105,
            item_counts: vec![
                ItemKindCount { kind: "Defines".to_string(), count: 100 },
                ItemKindCount { kind: "SubsectionTitle".to_string(), count: 5 },
            ],
        };

        assert_eq!(
            format_info_report(&report),
            concat!(
                "Collection  Big\n",
                "Files       12\n",
                "Items       105\n\n",
                "Breakdown\n",
                "  Defines          100\n",
                "  SubsectionTitle    5",
            )
        );
    }

    #[test]
    fn golden_examples_counts_match_structural_top_level_items() {
        use crate::backend::collection::SourceCollection;
        use crate::events::EventLog;
        use crate::frontend::TopLevelItem;
        use std::collections::BTreeMap;

        let examples = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/goldens/examples"));
        let result = info(examples, false, None);
        assert!(result.successful, "{:#?}", result.event_log.events());

        let report = result.info_report.expect("report");
        let reported_counts: BTreeMap<String, usize> = report
            .item_counts
            .iter()
            .map(|entry| (entry.kind.clone(), entry.count))
            .collect();

        let mut parse_log = EventLog::new();
        let mut collection =
            SourceCollection::load_allowing_missing_ids(examples, &mut parse_log, "info_test");
        collection.parse_structural(&mut parse_log, "info_test");

        let mut structural_counts: BTreeMap<String, usize> = BTreeMap::new();
        for file in collection.all_parsed_files() {
            for item in &file.document.items {
                let kind = item.kind_name();
                assert!(
                    TopLevelItem::is_kind_label(kind),
                    "TopLevelItem::is_kind_label must accept `{kind}`"
                );
                *structural_counts.entry(kind.to_string()).or_insert(0) += 1;
            }
        }

        assert_eq!(reported_counts, structural_counts);
        assert_eq!(
            report.total_items,
            structural_counts.values().sum::<usize>()
        );
        assert_eq!(report.item_counts.len(), 22);
    }
}
