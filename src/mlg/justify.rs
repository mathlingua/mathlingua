use crate::backend::collection::SourceCollection;
use crate::backend::semantic::{ProofTreePlan, format_proof_tree_entry, run_justify_search};
use crate::events::{EventLog, EventLogListener};
use crate::frontend::{ProtoGroup, ProtoParser};
use crate::mlg::util::no_errors_since;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub struct JustifyResult {
    pub event_log: EventLog,
    pub successful: bool,
    pub justified_count: usize,
    pub unsolved_count: usize,
    pub files_updated: usize,
}

/// Offline obligation-driven justification synthesizer (`mlg justify`).
///
/// Runs a semantic pass to collect failed obligations, searches the collection's
/// `Axiom:` and `Theorem:` rules up to `max_depth`, and writes minimal
/// `Appendix: . justification:` entries (auto-generating unique labels for
/// nested scopes when needed).
pub fn justify(
    cwd: &Path,
    paths: &[PathBuf],
    max_depth: usize,
    dry_run: bool,
    diff: bool,
    listener: Option<Box<dyn EventLogListener>>,
) -> JustifyResult {
    let mut event_log = EventLog::new();
    if let Some(listener) = listener {
        event_log.add_boxed_listener(listener);
    }

    let starting_event_count = event_log.events().len();
    let (justified_count, unsolved_count, files_updated) =
        justify_in(cwd, paths, max_depth, dry_run, diff, &mut event_log);
    let successful = no_errors_since(&event_log, starting_event_count);

    JustifyResult {
        event_log,
        successful,
        justified_count,
        unsolved_count,
        files_updated,
    }
}

// =============================================================================

const ORIGIN: &str = "mlg_justify";

fn justify_in(
    cwd: &Path,
    paths: &[PathBuf],
    max_depth: usize,
    dry_run: bool,
    diff: bool,
    event_log: &mut EventLog,
) -> (usize, usize, usize) {
    let mut collection = SourceCollection::load_allowing_missing_ids(cwd, event_log, ORIGIN);
    if event_log.has_errors() {
        return (0, 0, 0);
    }
    collection.parse_structural(event_log, ORIGIN);
    if event_log.has_errors() {
        return (0, 0, 0);
    }

    let resolved_targets: Vec<PathBuf> = paths
        .iter()
        .map(|p| {
            let full = if p.is_absolute() {
                p.clone()
            } else {
                cwd.join(p)
            };
            full.canonicalize().unwrap_or(full)
        })
        .collect();

    let all_parsed: Vec<_> = collection.all_parsed_files().cloned().collect();
    let report = run_justify_search(&all_parsed, &resolved_targets, max_depth);

    for (path, _item_index, row, goal_text) in &report.unsolved {
        let location_suffix = row.map(|r| format!(":{}", r + 1)).unwrap_or_default();
        event_log.user_warning(
            Some(ORIGIN),
            format!(
                "Could not synthesize justification for `{goal_text}` at {}{location_suffix} (max-depth={max_depth})",
                display_relative_path(cwd, path)
            ),
        );
    }

    if report.solved.is_empty() {
        if report.unsolved.is_empty() {
            event_log.user_log(Some(ORIGIN), "No missing justifications found.");
        } else {
            event_log.user_log(
                Some(ORIGIN),
                format!(
                    "No justifications synthesized ({} obligation(s) remained unsolved).",
                    report.unsolved.len()
                ),
            );
        }
        return (0, report.unsolved.len(), 0);
    }

    let mut by_file: BTreeMap<PathBuf, Vec<ProofTreePlan>> = BTreeMap::new();
    for plan in report.solved {
        by_file.entry(plan.path.clone()).or_default().push(plan);
    }

    let mut total_justified = 0usize;
    let mut files_updated = 0usize;

    for (path, plans) in by_file {
        let Ok(original) = fs::read_to_string(&path) else {
            event_log.user_error(
                Some(ORIGIN),
                format!("Could not read `{}`", path.display()),
            );
            continue;
        };

        let (updated, inserted_here) = apply_plans_to_source(&original, &plans);
        if inserted_here == 0 || updated == original {
            continue;
        }

        total_justified += inserted_here;
        files_updated += 1;

        if diff || dry_run {
            let rel = display_relative_path(cwd, &path);
            let rendered_diff = render_simple_diff(&rel, &original, &updated);
            if !rendered_diff.is_empty() {
                event_log.user_log(Some(ORIGIN), rendered_diff);
            }
        }

        if !dry_run && let Err(error) = fs::write(&path, &updated) {
            event_log.user_error(
                Some(ORIGIN),
                format!("Could not write `{}`: {error}", path.display()),
            );
        }
    }

    let verb = if dry_run {
        "Would synthesize"
    } else {
        "Synthesized"
    };
    let unsolved_note = if report.unsolved.is_empty() {
        String::new()
    } else {
        format!(" ({} obligation(s) unsolved)", report.unsolved.len())
    };
    event_log.user_log(
        Some(ORIGIN),
        format!(
            "{verb} {total_justified} justification(s) across {files_updated} file(s){unsolved_note}."
        ),
    );

    (total_justified, report.unsolved.len(), files_updated)
}

fn display_relative_path(cwd: &Path, path: &Path) -> String {
    let cwd_canon = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let path_canon = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    path_canon
        .strip_prefix(&cwd_canon)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Applies all synthesized `ProofTreePlan`s for one file, returning `(new_source, inserted_count)`.
fn apply_plans_to_source(source: &str, plans: &[ProofTreePlan]) -> (String, usize) {
    let has_trailing_newline = source.ends_with('\n');
    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();

    let mut proto_log = EventLog::new();
    let proto_groups = ProtoParser::new(source, &mut proto_log).parse();
    let spans = compute_proto_group_line_spans(&proto_groups, lines.len());

    let mut by_item: BTreeMap<usize, Vec<&ProofTreePlan>> = BTreeMap::new();
    for plan in plans {
        by_item.entry(plan.item_index).or_default().push(plan);
    }

    let mut inserted_total = 0usize;

    // Apply in reverse item order so earlier line numbers remain stable.
    for (item_index, item_plans) in by_item.into_iter().rev() {
        let Some(&(item_start, item_end)) = spans.get(item_index) else {
            continue;
        };
        if item_start >= lines.len() || item_end > lines.len() || item_start >= item_end {
            continue;
        }

        let mut used_labels = collect_labels_in_lines(&lines[item_start..item_end]);
        let mut auto_label_for_row: HashMap<usize, String> = HashMap::new();
        let mut seen_entries: HashSet<(Option<String>, String)> = HashSet::new();
        let mut formatted_entries = Vec::new();

        for plan in item_plans {
            let for_label = if !plan.needs_nested_label {
                None
            } else if let Some(existing) = &plan.existing_label {
                Some(existing.clone())
            } else if let Some(row) = plan.row
                && row >= item_start
                && row < item_end
            {
                if let Some(lbl) = auto_label_for_row.get(&row) {
                    Some(lbl.clone())
                } else {
                    let fresh = next_unique_auto_label(&mut used_labels);
                    lines[row] = wrap_line_with_label(&lines[row], &fresh);
                    auto_label_for_row.insert(row, fresh.clone());
                    Some(fresh)
                }
            } else {
                None
            };

            let dedup_key = (for_label.clone(), plan.goal_text.clone());
            if !seen_entries.insert(dedup_key) {
                continue;
            }

            let entry_text = format_proof_tree_entry(&plan.proof, for_label.as_deref(), 2);
            if !entry_text.is_empty() {
                formatted_entries.push(entry_text);
                inserted_total += 1;
            }
        }

        if formatted_entries.is_empty() {
            continue;
        }

        insert_justification_entries_into_item(
            &mut lines,
            item_start,
            item_end,
            &formatted_entries,
        );
    }

    let mut out = lines.join("\n");
    if has_trailing_newline {
        out.push('\n');
    }
    (out, inserted_total)
}

/// Computes `[start_row, end_row_exclusive)` line spans for each top-level `ProtoGroup`.
fn compute_proto_group_line_spans(
    groups: &[ProtoGroup],
    total_lines: usize,
) -> Vec<(usize, usize)> {
    let mut starts = Vec::with_capacity(groups.len());
    for group in groups {
        let start = group.metadata.row.min(total_lines);
        starts.push(start);
    }
    let mut spans = Vec::with_capacity(groups.len());
    for (idx, &start) in starts.iter().enumerate() {
        let raw_end = starts.get(idx + 1).copied().unwrap_or(total_lines);
        spans.push((start, raw_end));
    }
    spans
}

fn collect_labels_in_lines(lines: &[String]) -> HashSet<String> {
    let mut labels = HashSet::new();
    for line in lines {
        let mut rest = line.as_str();
        while let Some(pos) = rest.find("[:") {
            let after = &rest[pos + 2..];
            if let Some(end) = after.find(":]") {
                let name = after[..end].trim();
                if !name.is_empty() {
                    labels.insert(name.to_owned());
                }
                rest = &after[end + 2..];
            } else {
                break;
            }
        }
        let trimmed = line.trim();
        if trimmed.starts_with('[')
            && trimmed.ends_with(']')
            && !trimmed.starts_with("[\\")
            && !trimmed.starts_with("[#")
            && !trimmed.starts_with("[$")
        {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            if !inner.is_empty() {
                labels.insert(inner.to_owned());
            }
        }
    }
    labels
}

fn next_unique_auto_label(used: &mut HashSet<String>) -> String {
    let mut n = 1usize;
    loop {
        let candidate = format!("auto.{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// Wraps a clause or specification line with `(. ... .)[:label:]` while preserving
/// leading indentation, list bullet (`. `), inline section prefix (`then: `, etc.),
/// and any trailing `-- comment`.
fn wrap_line_with_label(line: &str, label: &str) -> String {
    // Split off trailing comment if outside quotes.
    let (code_part, comment_part) = split_trailing_comment(line);
    let trimmed_end = code_part.trim_end();
    if trimmed_end.ends_with(":]") {
        return line.to_owned();
    }

    let leading_ws_len = trimmed_end.len() - trimmed_end.trim_start().len();
    let indent = &trimmed_end[..leading_ws_len];
    let body = &trimmed_end[leading_ws_len..];

    let wrapped = if let Some(after_bullet) = body.strip_prefix(". ") {
        format!("{indent}. (.{after_bullet}.)[:{label}:]")
    } else if let Some(colon_pos) = find_inline_section_colon(body) {
        let prefix = &body[..=colon_pos];
        let rest = body[colon_pos + 1..].trim_start();
        if rest.is_empty() {
            return line.to_owned();
        }
        format!("{indent}{prefix} (.{rest}.)[:{label}:]")
    } else {
        format!("{indent}(.{body}.)[:{label}:]")
    };

    if comment_part.is_empty() {
        wrapped
    } else {
        format!("{wrapped}{comment_part}")
    }
}

fn split_trailing_comment(line: &str) -> (&str, &str) {
    let bytes = line.as_bytes();
    let mut in_quotes = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && bytes[i] == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            let cut = line[..i].trim_end().len();
            return (&line[..cut], &line[cut..]);
        }
        i += 1;
    }
    (line, "")
}

fn find_inline_section_colon(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
        i += 1;
    }
    if i > 0 && bytes.get(i) == Some(&b':') && bytes.get(i + 1) == Some(&b' ') {
        Some(i)
    } else {
        None
    }
}

/// Inserts formatted `. have:` entries into the target item's `Appendix: . justification:`
/// (creating `Appendix:` and/or `. justification:` right before `Id:` when absent).
fn insert_justification_entries_into_item(
    lines: &mut Vec<String>,
    item_start: usize,
    item_end: usize,
    entries: &[String],
) {
    // Trim trailing blank/comment lines belonging to the inter-item separator.
    let mut effective_end = item_end;
    while effective_end > item_start && lines[effective_end - 1].trim().is_empty() {
        effective_end -= 1;
    }

    let id_row = (item_start..effective_end).find(|&r| lines[r].starts_with("Id:"));
    let appendix_row = (item_start..effective_end).find(|&r| lines[r].trim_end() == "Appendix:");

    let new_entry_lines: Vec<String> = entries
        .iter()
        .flat_map(|block| block.lines().map(str::to_owned))
        .collect();

    if let Some(app_row) = appendix_row {
        let app_end = id_row.unwrap_or(effective_end);
        // Look for an existing `. justification:` inside `Appendix:`.
        if let Some(just_row) = (app_row + 1..app_end)
            .find(|&r| lines[r].trim_end() == ". justification:")
        {
            // Find the end of the `. justification:` block (all lines indented >= 2 spaces).
            let mut insert_at = just_row + 1;
            while insert_at < app_end
                && (lines[insert_at].starts_with("  ") || lines[insert_at].trim().starts_with("--"))
            {
                insert_at += 1;
            }
            lines.splice(insert_at..insert_at, new_entry_lines);
        } else {
            // Insert `. justification:` at the end of `Appendix:` (just before `Id:`).
            let mut block = Vec::with_capacity(new_entry_lines.len() + 1);
            block.push(". justification:".to_owned());
            block.extend(new_entry_lines);
            lines.splice(app_end..app_end, block);
        }
    } else {
        // Insert a fresh `Appendix:` + `. justification:` right before `Id:` (or at item end).
        let insert_at = id_row.unwrap_or(effective_end);
        let mut block = Vec::with_capacity(new_entry_lines.len() + 2);
        block.push("Appendix:".to_owned());
        block.push(". justification:".to_owned());
        block.extend(new_entry_lines);
        lines.splice(insert_at..insert_at, block);
    }
}

fn render_simple_diff(rel_path: &str, original: &str, updated: &str) -> String {
    let old_lines: Vec<&str> = original.lines().collect();
    let new_lines: Vec<&str> = updated.lines().collect();
    let mut out = Vec::new();
    out.push(format!("--- a/{rel_path}"));
    out.push(format!("+++ b/{rel_path}"));

    // Simple LCS diff so small localized edits display cleanly.
    let n = old_lines.len();
    let m = new_lines.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old_lines[i] == new_lines[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut ops: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old_lines[i] == new_lines[j] {
            ops.push((' ', old_lines[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(('-', old_lines[i]));
            i += 1;
        } else {
            ops.push(('+', new_lines[j]));
            j += 1;
        }
    }
    while i < n {
        ops.push(('-', old_lines[i]));
        i += 1;
    }
    while j < m {
        ops.push(('+', new_lines[j]));
        j += 1;
    }

    // Print changed ranges with 2 lines of context.
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter_map(|(idx, (tag, _))| (*tag != ' ').then_some(idx))
        .collect();
    if changed.is_empty() {
        return String::new();
    }

    let mut printed = vec![false; ops.len()];
    for idx in changed {
        let lo = idx.saturating_sub(2);
        let hi = (idx + 2).min(ops.len().saturating_sub(1));
        for slot in &mut printed[lo..=hi] {
            *slot = true;
        }
    }
    let mut prev_printed = false;
    for (idx, (tag, line)) in ops.iter().enumerate() {
        if printed[idx] {
            if !prev_printed && idx > 0 {
                out.push("@@ ... @@".to_owned());
            }
            out.push(format!("{tag}{line}"));
            prev_printed = true;
        } else {
            prev_printed = false;
        }
    }
    out.join("\n")
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::justify;
    use crate::backend::config::default_config_contents;
    use crate::events::Event;
    use crate::mlg::check::check;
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
                "mlg-justify-test-{}-{unique}-{id}",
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

    fn write_collection(root: &Path, filename: &str, body: &str) -> PathBuf {
        let content = root.join("content");
        fs::create_dir_all(&content).unwrap();
        fs::write(root.join("mlg.json"), default_config_contents()).unwrap();
        let file = content.join(filename);
        fs::write(&file, body).unwrap();
        file
    }

    #[test]
    fn justify_synthesizes_depth3_chain_and_passes_mlg_check() {
        let dir = TestDir::new();
        let file = write_collection(
            dir.path(),
            "chain.mlg",
            r#"[\tA]
Declares: X
Appendix:
. called: "A"
Id: "11111111-1111-4111-8111-111111111101"


[\tB]
Declares: X
Appendix:
. called: "B"
Id: "11111111-1111-4111-8111-111111111102"


[\tC]
Declares: X
Appendix:
. called: "C"
Id: "11111111-1111-4111-8111-111111111103"


[\tD]
Declares: X
Appendix:
. called: "D"
Id: "11111111-1111-4111-8111-111111111104"


[\needs.D{x}]
Defines: y is \tD
when: x is? \tD
Appendix:
. called: "needs D"
Id: "11111111-1111-4111-8111-111111111105"


[\a.to.b]
Axiom:
given: x is \tA
then: x is? \tB
Appendix:
. called: "A to B"
Id: "11111111-1111-4111-8111-111111111106"


[\b.to.c]
Axiom:
given: x is \tB
then: x is? \tC
Appendix:
. called: "B to C"
Id: "11111111-1111-4111-8111-111111111107"


[\c.to.d]
Theorem:
given: x is \tC
then: x is? \tD
Appendix:
. called: "C to D"
Id: "11111111-1111-4111-8111-111111111108"


[\target]
Theorem:
given: x is \tA
then: \needs.D{x} = \needs.D{x}
Id: "11111111-1111-4111-8111-111111111109"
"#,
        );

        // Before justify, `mlg check` fails on missing `x is? \tD`.
        assert!(!check(dir.path(), &[], None).successful);

        // `--dry-run --diff` previews without modifying the file.
        let original = fs::read_to_string(&file).unwrap();
        let preview = justify(dir.path(), &[], 3, true, true, None);
        assert!(preview.successful);
        assert_eq!(preview.justified_count, 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(
            preview
                .event_log
                .events()
                .iter()
                .filter_map(Event::as_message)
                .any(|m| m.message.contains("+    . notice: x is? \\tB")),
            "expected forward chain diff preview"
        );

        // Actual justify writes the chain and makes `mlg check` pass cleanly.
        let res = justify(dir.path(), &[], 3, false, false, None);
        assert!(res.successful);
        assert_eq!(res.justified_count, 1);
        assert_eq!(res.unsolved_count, 0);

        let updated = fs::read_to_string(&file).unwrap();
        assert!(updated.contains("notice: x is? \\tB"), "{updated}");
        assert!(updated.contains("thus: x is? \\tC"), "{updated}");
        assert!(updated.contains("thus: x is? \\tD"), "{updated}");
        assert!(!updated.contains("for:"), "top-level obligation needs no for:\n{updated}");

        let checked = check(dir.path(), &[], None);
        assert!(
            checked.successful,
            "file must pass mlg check after mlg justify:\n{updated}\n{:#?}",
            checked.event_log.events()
        );
    }

    #[test]
    fn justify_auto_labels_nested_scope_avoiding_collisions_and_handles_branching() {
        let dir = TestDir::new();
        let file = write_collection(
            dir.path(),
            "nested.mlg",
            r#"[\set]
Declares: X
Enables:
. capability: x_ "in" X :-> \\abstract
Appendix:
. called: "set"
Id: "22222222-2222-4222-8222-222222222201"


[\tA]
Declares: X
Appendix:
. called: "A"
Id: "22222222-2222-4222-8222-222222222202"


[\tB]
Declares: X
Appendix:
. called: "B"
Id: "22222222-2222-4222-8222-222222222203"


[\tC]
Declares: X
Appendix:
. called: "C"
Id: "22222222-2222-4222-8222-222222222204"


[\tE]
Declares: X
Appendix:
. called: "E"
Id: "22222222-2222-4222-8222-222222222205"


[\needs.E{x}]
Defines: y is \tE
when: x is? \tE
Appendix:
. called: "needs E"
Id: "22222222-2222-4222-8222-222222222206"


[\nested.target]
Theorem:
given: S is \set
then:
. forAll: x "in" S
  where: (.x is? \tA.)[:auto.1:]
  then:
  . \needs.E{x} = \needs.E{x}
Id: "22222222-2222-4222-8222-222222222207"


-- Defined AFTER \nested.target to verify non-linear theorem lookup still works.
[\a.to.b]
Axiom:
given: x is \tA
then: x is? \tB
Appendix:
. called: "A to B"
Id: "22222222-2222-4222-8222-222222222208"


[\a.to.c]
Axiom:
given: x is \tA
then: x is? \tC
Appendix:
. called: "A to C"
Id: "22222222-2222-4222-8222-222222222209"


[\bc.to.e]
Theorem:
given: x is \tB
where: x is? \tC
then: x is? \tE
Appendix:
. called: "B and C to E"
Id: "22222222-2222-4222-8222-222222222210"
"#,
        );

        let res = justify(dir.path(), &[], 3, false, false, None);
        assert!(res.successful);
        assert_eq!(res.justified_count, 1);
        assert_eq!(res.unsolved_count, 0);

        let updated = fs::read_to_string(&file).unwrap();
        assert!(
            updated.contains("[:auto.2:]"),
            "should avoid colliding with existing [:auto.1:]:\n{updated}"
        );
        assert!(
            updated.contains("for: (:auto.2:)"),
            "should anchor justification to (:auto.2:):\n{updated}"
        );
        assert!(
            updated.contains("by: \\bc.to.e"),
            "should emit branching backward justification:\n{updated}"
        );

        let checked = check(dir.path(), &[], None);
        assert!(
            checked.successful,
            "nested auto-labeled file must pass mlg check:\n{updated}\n{:#?}",
            checked.event_log.events()
        );
    }

    #[test]
    fn justify_prefers_axiom_over_theorem_and_respects_max_depth() {
        let dir = TestDir::new();
        let file = write_collection(
            dir.path(),
            "rank.mlg",
            r#"[\tA]
Declares: X
Appendix:
. called: "A"
Id: "33333333-3333-4333-8333-333333333301"


[\tB]
Declares: X
Appendix:
. called: "B"
Id: "33333333-3333-4333-8333-333333333302"


[\needs.B{x}]
Defines: y is \tB
when: x is? \tB
Appendix:
. called: "needs B"
Id: "33333333-3333-4333-8333-333333333303"


[\thm.ab]
Theorem:
given: x is \tA
then: x is? \tB
Appendix:
. called: "theorem A to B"
Id: "33333333-3333-4333-8333-333333333304"


[\ax.ab]
Axiom:
given: x is \tA
then: x is? \tB
Appendix:
. called: "axiom A to B"
Id: "33333333-3333-4333-8333-333333333305"


[\target]
Theorem:
given: x is \tA
then: \needs.B{x} = \needs.B{x}
Id: "33333333-3333-4333-8333-333333333306"
"#,
        );

        let res = justify(dir.path(), &[], 1, false, false, None);
        assert!(res.successful);
        assert_eq!(res.justified_count, 1);

        let updated = fs::read_to_string(&file).unwrap();
        assert!(
            updated.contains("by: \\ax.ab"),
            "expected Axiom \\ax.ab to rank ahead of Theorem \\thm.ab:\n{updated}"
        );
        assert!(check(dir.path(), &[], None).successful);
    }
}
