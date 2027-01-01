use crate::events::{Event, EventLog};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(crate) mod formulation;
pub(crate) mod proto;
pub(crate) mod structural;
pub use formulation::ast::*;
pub use structural::ast::*;
pub use structural::parse_document;
pub(crate) use formulation::{
    parse_command_header, parse_expression, parse_form_or_declaration, parse_is_via_statement,
    parse_refined_declaration_statement, parse_topic_header,
};
pub(crate) use proto::Parser as ProtoParser;
pub(crate) use proto::ast::{
    Argument as ProtoArgument, Group as ProtoGroup, Section as ProtoSection,
};

#[derive(Clone, Debug)]
pub struct ParsedSourceFile {
    pub path: PathBuf,
    pub source: String,
    pub document: Document,
    pub item_ids: Vec<TopLevelItemId>,
    pub view_metadata: SourceFileViewMetadata,
    pub(crate) proto_groups: Option<Arc<Vec<ProtoGroup>>>,
}

impl ParsedSourceFile {
    /// Returns the cached proto groups from the initial parse, falling back to
    /// parsing `self.source` only when constructed without cached groups (e.g.
    /// in unit tests).
    pub(crate) fn proto_groups(&self) -> Cow<'_, [ProtoGroup]> {
        if let Some(groups) = &self.proto_groups {
            Cow::Borrowed(groups.as_slice())
        } else {
            let mut discarded = EventLog::new();
            Cow::Owned(ProtoParser::new(&self.source, &mut discarded).parse())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopLevelItemId {
    pub value: Option<String>,
    pub group_row: usize,
    pub id_row: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceFileViewMetadata {
    pub hidden: bool,
    pub title: Option<String>,
}

pub fn parse_source_file(
    path: &Path,
    event_log: &mut EventLog,
    origin: &str,
) -> Option<ParsedSourceFile> {
    event_log.system_debug(Some(origin), format!("Parsing {}", path.display()));

    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            event_log.user_error_at_path(
                Some(origin),
                path.to_path_buf(),
                format!("Failed to read file: {error}"),
            );
            return None;
        }
    };

    Some(parse_source_file_from_source(
        path.to_path_buf(),
        source,
        event_log,
    ))
}

pub(crate) fn parse_source_file_from_source(
    path: PathBuf,
    source: String,
    event_log: &mut EventLog,
) -> ParsedSourceFile {
    let mut file_event_log = EventLog::new();
    let groups = {
        let mut parser = ProtoParser::new(&source, &mut file_event_log);
        parser.parse()
    };
    let proto_events = file_event_log.events().to_vec();
    parse_source_file_from_proto(path, source, groups, proto_events, event_log)
}

pub(crate) fn parse_source_file_from_proto(
    path: PathBuf,
    source: String,
    groups: Vec<ProtoGroup>,
    proto_events: Vec<Event>,
    event_log: &mut EventLog,
) -> ParsedSourceFile {
    let mut file_event_log = EventLog::new();
    for event in proto_events {
        file_event_log.push(event);
    }
    let document = structural::parse_document_from_groups(&groups, &mut file_event_log);
    let item_ids = top_level_item_ids_from_groups(&groups);

    for event in file_event_log.events() {
        event_log.push(event.clone().with_file_path(path.clone()));
    }

    ParsedSourceFile {
        path,
        source,
        document,
        item_ids,
        view_metadata: SourceFileViewMetadata::default(),
        proto_groups: Some(Arc::new(groups)),
    }
}

#[cfg(test)]
pub(crate) fn top_level_item_ids(source: &str) -> Vec<TopLevelItemId> {
    let mut event_log = EventLog::new();
    let groups = {
        let mut parser = ProtoParser::new(source, &mut event_log);
        parser.parse()
    };

    top_level_item_ids_from_groups(&groups)
}

pub(crate) fn top_level_item_ids_from_groups(groups: &[ProtoGroup]) -> Vec<TopLevelItemId> {
    groups.iter().map(top_level_item_id).collect()
}

pub(crate) fn top_level_group_id(group: &ProtoGroup) -> Option<String> {
    group
        .sections
        .iter()
        .find(|section| section.label == "Id")
        .and_then(section_quoted_text)
}

pub(crate) fn strip_quoted_text(input: &str) -> Option<String> {
    let input = input.trim();
    if input.starts_with("\"\"\"") {
        if input.len() >= 6 && input[3..].ends_with("\"\"\"") {
            let inner = &input[3..input.len() - 3];
            return Some(inner.to_string());
        }
        return None;
    }
    let inner = input.strip_prefix('"')?.strip_suffix('"')?;
    Some(unescape_quoted_text(inner))
}

/// Unescapes a quoted text value's contents.
///
/// The only escape in a quoted text value is `\"` for a literal double quote;
/// backslashes are otherwise literal. This matters for embedded content that uses
/// backslashes meaningfully — LaTeX (`$A \times B$`, the `\\` line break) and the
/// MathLingua builtin sigil (`\\abstract`): a `\\` here must survive as `\\`, not
/// collapse to `\`, or the code fence a `Text:` value carries would be corrupted.
pub(crate) fn unescape_quoted_text(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(character) = chars.next() {
        if character == '\\' && chars.peek() == Some(&'"') {
            result.push('"');
            let _ = chars.next();
        } else {
            result.push(character);
        }
    }

    result
}

// =============================================================================

fn top_level_item_id(group: &ProtoGroup) -> TopLevelItemId {
    let id_section = group.sections.iter().find(|section| section.label == "Id");

    TopLevelItemId {
        value: id_section.and_then(section_quoted_text),
        group_row: group.metadata.row,
        id_row: id_section.map(|section| section.metadata.row),
    }
}

fn section_quoted_text(section: &ProtoSection) -> Option<String> {
    if let Some(text) = section.inline_argument.as_deref() {
        return strip_quoted_text(text);
    }

    section
        .arguments
        .iter()
        .find_map(|argument| match argument {
            ProtoArgument::Text(text) => strip_quoted_text(&text.text),
            _ => None,
        })
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::unescape_quoted_text;

    #[test]
    fn unescapes_only_escaped_quotes() {
        assert_eq!(unescape_quoted_text(r#"x_ \"in\" X"#), r#"x_ "in" X"#);
        assert_eq!(unescape_quoted_text(r#"\"set\""#), r#""set""#);
    }

    #[test]
    fn leaves_backslashes_literal() {
        // Single-backslash LaTeX and the double-backslash builtin sigil both survive
        // verbatim — only `\"` is an escape.
        assert_eq!(unescape_quoted_text(r"$A \times B$"), r"$A \times B$");
        assert_eq!(unescape_quoted_text(r"x_ \\abstract"), r"x_ \\abstract");
        assert_eq!(unescape_quoted_text(r"a \\ b"), r"a \\ b");
    }

    #[test]
    fn combines_escaped_quotes_with_literal_backslashes() {
        assert_eq!(
            unescape_quoted_text(r#". capability: x_ \"in\" X :-> \\abstract"#),
            r#". capability: x_ "in" X :-> \\abstract"#
        );
    }
}
