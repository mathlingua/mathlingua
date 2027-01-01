use super::model::{
    ArgumentView, CollectionView, DirectoryView, FileView, GroupView, InlineReferenceView,
    PageView, SectionView, TypeEntryView,
};
use super::render::{
    LocalAliasRender, RenderRegistry, build_linked_render_registry,
    definition_reference_keys_for_heading, join_title_parts, parse_local_alias_render,
    render_documented_text_latex, render_formulation_latex, render_group_heading_latex,
    render_group_parameter_destructurings, render_person_reference, render_refines_section_latex,
    render_resource_reference, render_scoped_text_markdown,
    render_scoped_text_markdown_with_labels, render_writing_alias_latex,
    resolve_topic_heading_latex, writing_alias_override,
};
use crate::backend::config::load_config;
use crate::backend::semantic::{CollectionTypeInfo, DocumentTypeInfo, TypeEntry};
use crate::events::{Event, EventLog, Level, Scope};
use crate::frontend::formulation::parse_resource_header;
use crate::frontend::{
    ParsedSourceFile, ProtoArgument, ProtoGroup, ProtoParser, ProtoSection, SourceFileViewMetadata,
    top_level_group_id, unescape_quoted_text,
};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// Builds the complete serialized view model for a MathLingua collection.
///
/// Files must already have passed the shared structural and semantic checking
/// passes.  This pass indexes the checked files for rendering and converts them
/// into JSON-friendly view models.  Returning `None` means a user-facing
/// blocking diagnostic has already been emitted to `event_log`.
pub fn build_collection_view(
    collection_root: &Path,
    parsed_files: &[ParsedSourceFile],
    directory_metadata: &[(PathBuf, SourceFileViewMetadata)],
    preface_files: &[(PathBuf, PathBuf)],
    event_log: &mut EventLog,
) -> Option<CollectionView> {
    build_collection_view_with_type_info(
        collection_root,
        parsed_files,
        directory_metadata,
        preface_files,
        &CollectionTypeInfo::new(),
        event_log,
    )
}

pub(crate) fn build_collection_view_with_type_info(
    collection_root: &Path,
    parsed_files: &[ParsedSourceFile],
    directory_metadata: &[(PathBuf, SourceFileViewMetadata)],
    preface_files: &[(PathBuf, PathBuf)],
    type_info: &CollectionTypeInfo,
    event_log: &mut EventLog,
) -> Option<CollectionView> {
    let mut proto_groups = BTreeMap::new();
    build_collection_view_with_cached_proto_groups(
        collection_root,
        parsed_files,
        directory_metadata,
        preface_files,
        type_info,
        &mut proto_groups,
        event_log,
    )
}

pub(crate) fn build_collection_view_with_cached_proto_groups(
    collection_root: &Path,
    parsed_files: &[ParsedSourceFile],
    directory_metadata: &[(PathBuf, SourceFileViewMetadata)],
    preface_files: &[(PathBuf, PathBuf)],
    type_info: &CollectionTypeInfo,
    proto_groups: &mut BTreeMap<PathBuf, Vec<ProtoGroup>>,
    event_log: &mut EventLog,
) -> Option<CollectionView> {
    let registry = build_linked_render_registry(parsed_files);
    let visible_files: Vec<(&ParsedSourceFile, Option<Vec<ProtoGroup>>)> = parsed_files
        .iter()
        .filter(|file| !file.view_metadata.hidden)
        .map(|file| (file, proto_groups.remove(&file.path)))
        .collect();
    let built_files: Vec<(Option<FileView>, Vec<Event>)> = if visible_files.len() <= 2 {
        visible_files
            .into_iter()
            .map(|(file, cached)| {
                let mut local_log = EventLog::new();
                let view = build_file_view(
                    collection_root,
                    file,
                    cached,
                    type_info.get(&file.path),
                    &registry,
                    &mut local_log,
                );
                (view, local_log.into_events())
            })
            .collect()
    } else {
        visible_files
            .into_par_iter()
            .map(|(file, cached)| {
                let mut local_log = EventLog::new();
                let view = build_file_view(
                    collection_root,
                    file,
                    cached,
                    type_info.get(&file.path),
                    &registry,
                    &mut local_log,
                );
                (view, local_log.into_events())
            })
            .collect()
    };
    let mut rendered_files = Vec::with_capacity(built_files.len());
    for (view, local_events) in built_files {
        for event in local_events {
            event_log.push(event);
        }
        rendered_files.push(view?);
    }

    let mut prefaces =
        build_directory_prefaces(collection_root, preface_files, &registry, event_log);

    // The content root's own preface (`content/_preface_.mlg`) belongs to the
    // collection cover, not to a listed directory.
    let (collection_preface, collection_preface_source) =
        match prefaces.remove("content").or_else(|| prefaces.remove("")) {
            Some((items, src)) => (items, Some(src)),
            None => (Vec::new(), None),
        };

    Some(CollectionView {
        title: collection_title(collection_root),
        preface: collection_preface,
        preface_source: collection_preface_source,
        directories: directory_metadata
            .iter()
            .filter(|(_, metadata)| !metadata.hidden)
            .filter_map(|(path, metadata)| {
                let path = relative_path(collection_root, path);
                if path == "content" {
                    return None;
                }

                let (preface, preface_source) = match prefaces.remove(&path) {
                    Some((items, src)) => (items, Some(src)),
                    None => (Vec::new(), None),
                };
                Some(DirectoryView {
                    path,
                    title: metadata.title.clone(),
                    preface,
                    preface_source,
                })
            })
            .collect(),
        files: rendered_files,
    })
}

pub(crate) enum SingleFileViewUpdate {
    File(FileView),
    CollectionPreface {
        preface: Vec<GroupView>,
        preface_source: Option<String>,
    },
    DirectoryPreface {
        path: String,
        preface: Vec<GroupView>,
        preface_source: Option<String>,
    },
}

pub(crate) fn build_single_file_view_with_cached_proto_groups(
    collection_root: &Path,
    target_path: &Path,
    parsed_files: &[ParsedSourceFile],
    preface_files: &[(PathBuf, PathBuf)],
    type_info: &CollectionTypeInfo,
    proto_groups: &mut BTreeMap<PathBuf, Vec<ProtoGroup>>,
    event_log: &mut EventLog,
) -> Option<SingleFileViewUpdate> {
    let registry = build_linked_render_registry(parsed_files);

    if let Some(file) = parsed_files
        .iter()
        .find(|file| !file.view_metadata.hidden && file.path == target_path)
    {
        let file_view = build_file_view(
            collection_root,
            file,
            proto_groups.remove(&file.path),
            type_info.get(&file.path),
            &registry,
            event_log,
        )?;
        return Some(SingleFileViewUpdate::File(file_view));
    }

    if let Some((directory, preface_path)) = preface_files
        .iter()
        .find(|(_, preface_path)| preface_path == target_path)
    {
        let single = vec![(directory.clone(), preface_path.clone())];
        let mut prefaces = build_directory_prefaces(collection_root, &single, &registry, event_log);
        let dir_rel = relative_path(collection_root, directory);
        let (items, src) = prefaces.remove(&dir_rel)?;
        if dir_rel == "content" || dir_rel.is_empty() {
            return Some(SingleFileViewUpdate::CollectionPreface {
                preface: items,
                preface_source: Some(src),
            });
        }
        return Some(SingleFileViewUpdate::DirectoryPreface {
            path: dir_rel,
            preface: items,
            preface_source: Some(src),
        });
    }

    None
}

pub fn build_single_group_view(
    group: ProtoGroup,
    source: String,
    type_info: Option<&DocumentTypeInfo>,
    registry: &RenderRegistry,
) -> GroupView {
    let id = top_level_group_id(&group).unwrap_or_default();
    group_view(group, source, type_info, registry, id)
}

/// Renders only a group's heading LaTeX and parameter destructuring LaTeX
/// (using an already-scoped registry), avoiding the full `GroupView` section
/// rendering work when validating LaTeX in `check_group_latex`.
pub(crate) fn group_heading_and_destructurings_latex(
    group: &ProtoGroup,
    registry: &RenderRegistry,
) -> (Option<String>, Vec<String>) {
    let kind = group
        .sections
        .first()
        .map(|section| section.label.as_str())
        .unwrap_or("Group");
    let primary_inline_argument = group
        .sections
        .first()
        .and_then(|section| section.inline_argument.as_deref());

    let heading_latex = person_heading_latex(kind, &group.sections)
        .or_else(|| topic_heading_latex(kind, group.heading.as_deref(), registry))
        .or_else(|| {
            render_group_heading_latex(
                kind,
                group.heading.as_deref(),
                primary_inline_argument,
                registry,
            )
        })
        .or_else(|| theorem_like_heading_latex(kind, group.heading.as_deref(), &group.sections));
    let parameter_destructurings =
        render_group_parameter_destructurings(kind, group.heading.as_deref(), registry);

    (heading_latex, parameter_destructurings)
}

/// Builds a lightweight structural/search `CollectionView` directly from
/// proto-parsed groups without semantic checking or LaTeX/Markdown rendering.
pub(crate) fn build_lightweight_collection_index(
    collection_root: &Path,
    files: &[(&Path, &SourceFileViewMetadata, &str, &[ProtoGroup])],
    directory_metadata: &[(PathBuf, SourceFileViewMetadata)],
    preface_files: &[(PathBuf, PathBuf)],
    event_log: &mut EventLog,
) -> Option<CollectionView> {
    let rendered_files = files
        .iter()
        .map(|(path, metadata, source, groups)| {
            let group_sources = source_for_groups(source, groups);
            let mut items = Vec::with_capacity(groups.len());
            for (group, group_source) in groups.iter().zip(group_sources) {
                let id = top_level_group_id(group).unwrap_or_default();
                let description = documented_description_text(group);
                if description
                    .as_deref()
                    .is_some_and(|text| !text.trim().is_empty())
                {
                    items.push(GroupView {
                        id: if id.is_empty() {
                            "description".to_string()
                        } else {
                            format!("{id}-description")
                        },
                        kind: "Text".to_string(),
                        definition_keys: Vec::new(),
                        heading: None,
                        heading_latex: None,
                        parameter_destructurings: Vec::new(),
                        body_text: None,
                        description_text: None,
                        proof_text: None,
                        proof_source: None,
                        page: None,
                        source: String::new(),
                        has_unverified_justifications: false,
                        sections: Vec::new(),
                    });
                }
                let kind = group
                    .sections
                    .first()
                    .map(|section| section.label.clone())
                    .unwrap_or_else(|| "Group".to_string());
                items.push(GroupView {
                    id,
                    kind,
                    definition_keys: definition_reference_keys_for_heading(
                        group.heading.as_deref(),
                    ),
                    heading: group.heading.clone(),
                    heading_latex: None,
                    parameter_destructurings: Vec::new(),
                    body_text: None,
                    description_text: None,
                    proof_text: None,
                    proof_source: None,
                    page: None,
                    source: group_source,
                    has_unverified_justifications: false,
                    sections: Vec::new(),
                });
            }
            FileView {
                path: relative_path(collection_root, path),
                title: metadata.title.clone(),
                source: (*source).to_string(),
                items,
            }
        })
        .collect::<Vec<_>>();

    let mut preface_nonempty: BTreeMap<String, bool> = BTreeMap::new();
    for (directory, preface_path) in preface_files {
        let Ok(source) = std::fs::read_to_string(preface_path) else {
            continue;
        };
        let mut proto_log = EventLog::new();
        let groups = ProtoParser::new(&source, &mut proto_log).parse();
        for event in proto_log.events() {
            event_log.push(event.clone().with_file_path(preface_path.clone()));
        }
        if has_blocking_user_issues(proto_log.events()) {
            continue;
        }
        preface_nonempty.insert(relative_path(collection_root, directory), !groups.is_empty());
    }

    let placeholder_preface = || {
        vec![GroupView {
            id: String::new(),
            kind: "Text".to_string(),
            definition_keys: Vec::new(),
            heading: None,
            heading_latex: None,
            parameter_destructurings: Vec::new(),
            body_text: None,
            description_text: None,
            proof_text: None,
            proof_source: None,
            page: None,
            source: String::new(),
            has_unverified_justifications: false,
            sections: Vec::new(),
        }]
    };

    Some(CollectionView {
        title: collection_title(collection_root),
        preface: Vec::new(),
        preface_source: None,
        directories: directory_metadata
            .iter()
            .filter(|(_, metadata)| !metadata.hidden)
            .filter_map(|(path, metadata)| {
                let path = relative_path(collection_root, path);
                if path == "content" {
                    return None;
                }
                let has_preface = preface_nonempty.get(&path).copied().unwrap_or(false);
                Some(DirectoryView {
                    path,
                    title: metadata.title.clone(),
                    preface: if has_preface {
                        placeholder_preface()
                    } else {
                        Vec::new()
                    },
                    preface_source: None,
                })
            })
            .collect(),
        files: rendered_files,
    })
}

// =============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SectionContext {
    Default,
    Documented,
}

#[derive(Clone, Copy)]
enum DocumentedRenderKind {
    Called,
    Written,
}

/// Renders each directory's optional `_preface_.mlg` into view items, keyed by
/// the directory's collection-relative path, paired with the raw source string.
fn build_directory_prefaces(
    collection_root: &Path,
    preface_files: &[(PathBuf, PathBuf)],
    registry: &RenderRegistry,
    event_log: &mut EventLog,
) -> BTreeMap<String, (Vec<GroupView>, String)> {
    let mut prefaces = BTreeMap::new();

    for (directory, preface_path) in preface_files {
        let Ok(source) = std::fs::read_to_string(preface_path) else {
            continue;
        };

        let mut proto_log = EventLog::new();
        let groups = ProtoParser::new(&source, &mut proto_log).parse();
        for event in proto_log.events() {
            event_log.push(event.clone().with_file_path(preface_path.clone()));
        }
        if has_blocking_user_issues(proto_log.events()) {
            continue;
        }

        let group_sources = source_for_groups(&source, &groups);
        let items = groups
            .into_iter()
            .zip(group_sources)
            .flat_map(|(group, source)| group_views(group, source, None, registry))
            .collect::<Vec<_>>();

        prefaces.insert(relative_path(collection_root, directory), (items, source));
    }

    prefaces
}

fn build_file_view(
    collection_root: &Path,
    file: &ParsedSourceFile,
    cached_groups: Option<Vec<ProtoGroup>>,
    type_info: Option<&DocumentTypeInfo>,
    registry: &RenderRegistry,
    event_log: &mut EventLog,
) -> Option<FileView> {
    let groups = match cached_groups {
        Some(groups) => groups,
        None => match &file.proto_groups {
            Some(groups) => (**groups).clone(),
            None => {
                let mut proto_log = EventLog::new();
                let groups = ProtoParser::new(&file.source, &mut proto_log).parse();
                for event in proto_log.events() {
                    event_log.push(event.clone().with_file_path(file.path.clone()));
                }
                if has_blocking_user_issues(proto_log.events()) {
                    return None;
                }
                groups
            }
        },
    };

    let group_sources = source_for_groups(&file.source, &groups);

    Some(FileView {
        path: relative_path(collection_root, &file.path),
        title: file.view_metadata.title.clone(),
        source: file.source.clone(),
        items: groups
            .into_iter()
            .zip(group_sources)
            .flat_map(|(group, source)| group_views(group, source, type_info, registry))
            .collect(),
    })
}

fn has_blocking_user_issues(events: &[Event]) -> bool {
    events.iter().filter_map(Event::as_message).any(|event| {
        event.scope == Scope::User && matches!(event.level, Level::Error | Level::Debug)
    })
}

/// The collection's display title: the `name` field from `mlg.json` when it is
/// set, otherwise the collection directory's own name.
///
/// The config wins because it is what the author chose to call the collection;
/// the directory name is only a stand-in for collections without a config (or
/// with an empty `name`).
pub(crate) fn collection_title(collection_root: &Path) -> String {
    let configured_name = load_config(collection_root).name;
    let configured_name = configured_name.trim();
    if !configured_name.is_empty() {
        return configured_name.to_string();
    }

    collection_root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("Mathlingua Collection")
        .to_string()
}

fn relative_path(collection_root: &Path, file: &Path) -> String {
    file.strip_prefix(collection_root)
        .unwrap_or(file)
        .display()
        .to_string()
}

fn source_for_groups(source: &str, groups: &[ProtoGroup]) -> Vec<String> {
    let lines = source.split('\n').collect::<Vec<_>>();

    groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let start = group.metadata.row.min(lines.len());
            let mut end = groups
                .get(index + 1)
                .map(|next| next.metadata.row)
                .unwrap_or(lines.len())
                .min(lines.len());

            while end > start && is_trailing_source_gap(lines[end - 1]) {
                end -= 1;
            }

            lines[start..end].join("\n")
        })
        .collect()
}

fn is_trailing_source_gap(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.is_empty() || trimmed.starts_with("--")
}

fn group_views(
    group: ProtoGroup,
    source: String,
    type_info: Option<&DocumentTypeInfo>,
    registry: &RenderRegistry,
) -> Vec<GroupView> {
    let id = top_level_group_id(&group).unwrap_or_default();
    let description = documented_description_text(&group);
    let desc_scoped = description
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .and_then(|_| scoped_registry_for_group(&group.sections, registry));
    let card = group_view(group, source, type_info, registry, id.clone());

    match description {
        Some(description) if !description.trim().is_empty() => {
            let desc_registry = desc_scoped.as_ref().unwrap_or(registry);
            vec![description_page_group(&id, description, desc_registry), card]
        }
        _ => vec![card],
    }
}

fn description_page_group(source_id: &str, text: String, registry: &RenderRegistry) -> GroupView {
    GroupView {
        id: if source_id.is_empty() {
            "description".to_string()
        } else {
            format!("{source_id}-description")
        },
        kind: "Text".to_string(),
        definition_keys: Vec::new(),
        heading: None,
        heading_latex: None,
        parameter_destructurings: Vec::new(),
        body_text: None,
        description_text: None,
        proof_text: None,
        proof_source: None,
        page: Some(PageView {
            kind: "Text".to_string(),
            text: render_scoped_text_markdown(&text, registry),
        }),
        source: String::new(),
        has_unverified_justifications: false,
        sections: Vec::new(),
    }
}

fn group_view(
    group: ProtoGroup,
    source: String,
    type_info: Option<&DocumentTypeInfo>,
    registry: &RenderRegistry,
    id: String,
) -> GroupView {
    let kind = group
        .sections
        .first()
        .map(|section| section.label.clone())
        .unwrap_or_else(|| "Group".to_string());
    let primary_inline_argument = group
        .sections
        .first()
        .and_then(|section| section.inline_argument.as_deref());

    // Item-level `Appendix: . writing:` overrides and `Appendix: . aliases:`
    // apply only within this item, so render this card through a scoped registry.
    let scoped_registry = scoped_registry_for_group(&group.sections, registry);
    let registry = scoped_registry.as_ref().unwrap_or(registry);

    let page = page_view(&kind, &group.sections, registry);
    let heading_latex = person_heading_latex(&kind, &group.sections)
        .or_else(|| topic_heading_latex(&kind, group.heading.as_deref(), registry))
        .or_else(|| {
            render_group_heading_latex(
                &kind,
                group.heading.as_deref(),
                primary_inline_argument,
                registry,
            )
        })
        .or_else(|| theorem_like_heading_latex(&kind, group.heading.as_deref(), &group.sections));
    let body_text = person_body_text(&kind, &group.sections, registry);
    let description_text = documented_description_text(&group)
        .map(|text| render_scoped_text_markdown(&text, registry))
        .filter(|text| !text.trim().is_empty());
    let proof_text = theorem_proof_text(&kind, &group.sections, registry);
    let proof_source = theorem_proof_source(&kind, &group.sections);
    let parameter_destructurings =
        render_group_parameter_destructurings(&kind, group.heading.as_deref(), registry);
    let section_heading = group.heading.clone();
    let has_unverified_justifications = group_has_unverified_justifications(&group.sections);
    let sections = group
        .sections
        .into_iter()
        // Proof prose has its own document-flow presentation after the theorem
        // card, rather than appearing as another labeled card section.
        .filter(|section| section.label != "Proof")
        .map(|section| {
            section_view(
                section,
                type_info,
                registry,
                SectionContext::Default,
                section_heading.as_deref(),
            )
        })
        .collect();

    GroupView {
        id,
        heading_latex,
        parameter_destructurings,
        body_text,
        description_text,
        proof_text,
        proof_source,
        definition_keys: definition_reference_keys_for_heading(group.heading.as_deref()),
        kind,
        heading: group.heading,
        page,
        source,
        has_unverified_justifications,
        sections,
    }
}

fn group_has_unverified_justifications(sections: &[ProtoSection]) -> bool {
    let Some(justification) = appendix_sub_section(sections, "justification") else {
        return false;
    };
    proto_section_has_unverified(justification)
}

fn proto_section_has_unverified(section: &ProtoSection) -> bool {
    if section.label == "unverified" {
        return true;
    }
    section.arguments.iter().any(|arg| match arg {
        ProtoArgument::Group(group) => group.sections.iter().any(proto_section_has_unverified),
        _ => false,
    })
}

/// A theorem's optional proof, rendered as prose outside the statement card.
fn theorem_proof_text(
    kind: &str,
    sections: &[ProtoSection],
    registry: &RenderRegistry,
) -> Option<String> {
    if kind != "Theorem" {
        return None;
    }

    sections
        .iter()
        .find(|section| section.label == "Proof")
        .and_then(section_text)
        .map(|text| {
            let label_links = collect_reference_label_links(sections, registry);
            let text =
                render_declared_references_in_text(&unindent_text(&text), sections, registry);
            render_scoped_text_markdown_with_labels(&text, registry, &label_links)
        })
        .filter(|text| !text.trim().is_empty())
}

fn appendix_sub_section<'a>(sections: &'a [ProtoSection], label: &str) -> Option<&'a ProtoSection> {
    let appendix = sections
        .iter()
        .find(|section| section.label == "Appendix")?;
    appendix
        .arguments
        .iter()
        .find_map(|argument| match argument {
            ProtoArgument::Group(group) => {
                group.sections.iter().find(|section| section.label == label)
            }
            _ => None,
        })
}

fn collect_reference_label_links(
    sections: &[ProtoSection],
    registry: &RenderRegistry,
) -> HashMap<String, String> {
    let mut links = HashMap::new();
    let Some(references) = appendix_sub_section(sections, "references") else {
        return links;
    };
    for argument in &references.arguments {
        match argument {
            ProtoArgument::Formulation(formulation) => {
                if let Some(label) = &formulation.label
                    && let Some(href) = resolve_resource_href(&formulation.text, registry)
                {
                    links.insert(label.clone(), href);
                }
            }
            ProtoArgument::Text(text) => {
                if let Some(label) = &text.label
                    && let Some(href) = resolve_resource_href(&text.text, registry)
                {
                    links.insert(label.clone(), href);
                }
            }
            ProtoArgument::Group(group) => {
                let labels = group
                    .sections
                    .iter()
                    .find(|s| s.label == "for")
                    .map(collect_proto_for_labels)
                    .unwrap_or_default();
                let href = group
                    .sections
                    .iter()
                    .find(|s| s.label == "entry")
                    .and_then(|entry| resolve_proto_entry_href(entry, registry));
                if let Some(href) = href {
                    for label in labels {
                        links.insert(label, href.clone());
                    }
                }
            }
        }
    }
    links
}

fn collect_proto_for_labels(section: &ProtoSection) -> Vec<String> {
    let mut labels = Vec::new();
    if let Some(inline) = &section.inline_argument
        && let Ok(parsed) = crate::frontend::formulation::parse_label_references(inline)
    {
        labels.extend(parsed.into_iter().map(|l| l.to_string()));
    }
    for arg in &section.arguments {
        if let ProtoArgument::Formulation(f) = arg
            && let Ok(parsed) = crate::frontend::formulation::parse_label_references(&f.text)
        {
            labels.extend(parsed.into_iter().map(|l| l.to_string()));
        }
    }
    labels
}

fn resolve_proto_entry_href(section: &ProtoSection, registry: &RenderRegistry) -> Option<String> {
    if let Some(inline) = &section.inline_argument
        && let Some(href) = resolve_resource_href(inline, registry)
    {
        return Some(href);
    }
    for arg in &section.arguments {
        match arg {
            ProtoArgument::Formulation(f) => {
                if let Some(href) = resolve_resource_href(&f.text, registry) {
                    return Some(href);
                }
            }
            ProtoArgument::Text(t) => {
                if let Some(href) = resolve_resource_href(&t.text, registry) {
                    return Some(href);
                }
            }
            ProtoArgument::Group(_) => {}
        }
    }
    None
}

fn resolve_resource_href(raw: &str, registry: &RenderRegistry) -> Option<String> {
    let source = strip_quoted_text(raw).unwrap_or_else(|| raw.trim().to_string());
    let reference = parse_resource_header(&source).ok()?;
    let rendered = render_resource_reference(&reference, registry);
    let href = rendered.href?;
    Some(href.replace('(', "%28").replace(')', "%29"))
}

fn theorem_proof_source(kind: &str, sections: &[ProtoSection]) -> Option<String> {
    if kind != "Theorem" {
        return None;
    }

    sections
        .iter()
        .find(|section| section.label == "Proof")
        .map(ToString::to_string)
}

/// Resolves resource citations declared by this item's `References:` section
/// before the proof is passed to the Markdown renderer. `References:` follows
/// `Proof:` in source order, but the whole item is available here, so citation
/// resolution is deliberately independent of textual order.
fn render_declared_references_in_text(
    text: &str,
    sections: &[ProtoSection],
    registry: &RenderRegistry,
) -> String {
    let mut raw_sources: Vec<&str> = Vec::new();
    if let Some(references) = appendix_sub_section(sections, "references") {
        if let Some(inline) = references.inline_argument.as_deref() {
            raw_sources.push(inline);
        }
        for argument in &references.arguments {
            match argument {
                ProtoArgument::Formulation(formulation) => {
                    raw_sources.push(formulation.text.as_str());
                }
                ProtoArgument::Text(text) => raw_sources.push(text.text.as_str()),
                ProtoArgument::Group(group) => {
                    if let Some(entry) = group.sections.iter().find(|s| s.label == "entry") {
                        if let Some(inline) = entry.inline_argument.as_deref() {
                            raw_sources.push(inline);
                        }
                        for arg in &entry.arguments {
                            match arg {
                                ProtoArgument::Formulation(f) => raw_sources.push(f.text.as_str()),
                                ProtoArgument::Text(t) => raw_sources.push(t.text.as_str()),
                                ProtoArgument::Group(_) => {}
                            }
                        }
                    }
                }
            }
        }
    }
    let mut replacements = raw_sources
        .into_iter()
        .filter_map(|source| {
            let source = strip_quoted_text(source).unwrap_or_else(|| source.to_string());
            let reference = parse_resource_header(&source).ok()?;
            let rendered = render_resource_reference(&reference, registry);
            let replacement = rendered.href.map_or(rendered.text.clone(), |href| {
                format!(
                    "[{}]({})",
                    escape_markdown_link_label(&rendered.text),
                    href.replace('(', "%28").replace(')', "%29")
                )
            });
            Some((source, replacement))
        })
        .collect::<Vec<_>>();

    // A longer page-qualified reference must win over its unqualified prefix.
    replacements.sort_by(|left, right| right.0.len().cmp(&left.0.len()));
    replacements
        .into_iter()
        .fold(text.to_string(), |text, (source, replacement)| {
            text.replace(&source, &replacement)
        })
}

fn escape_markdown_link_label(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// Returns a scoped `RenderRegistry` with any item-level `Appendix: . writing:`
/// overrides and `Appendix: . aliases:` rules applied, or `None` when the item
/// defines neither.
pub(super) fn scoped_registry_for_group(
    sections: &[ProtoSection],
    registry: &RenderRegistry,
) -> Option<RenderRegistry> {
    let item_writing_overrides = collect_item_writing_overrides(sections);
    let item_local_aliases = collect_item_local_aliases(sections);
    if item_writing_overrides.is_empty() && item_local_aliases.is_empty() {
        return None;
    }
    let mut scoped = registry.clone();
    if !item_writing_overrides.is_empty() {
        scoped = scoped.with_writing_overrides(item_writing_overrides);
    }
    if !item_local_aliases.is_empty() {
        scoped = scoped.with_local_aliases(item_local_aliases);
    }
    Some(scoped)
}

/// Collects the item-local expression aliases from an item's `Appendix: . aliases:`
/// section, paired with each alias's optional `written:` template.
fn collect_item_local_aliases(sections: &[ProtoSection]) -> Vec<LocalAliasRender> {
    let Some(aliases_section) = appendix_sub_section(sections, "aliases") else {
        return Vec::new();
    };
    aliases_section
        .arguments
        .iter()
        .filter_map(|argument| {
            let ProtoArgument::Group(alias_group) = argument else {
                return None;
            };
            let alias_sec = alias_group
                .sections
                .iter()
                .find(|section| section.label == "alias")?;
            let alias_text = alias_sec.inline_argument.as_deref().or_else(|| {
                alias_sec.arguments.iter().find_map(|arg| match arg {
                    ProtoArgument::Formulation(formulation) => Some(formulation.text.as_str()),
                    _ => None,
                })
            })?;
            let written = alias_group
                .sections
                .iter()
                .find(|section| section.label == "written")
                .and_then(first_section_text);
            parse_local_alias_render(alias_text, written)
        })
        .collect()
}

/// Collects the `name -> LaTeX body` overrides from an item's `Writing:` section.
///
/// The leading section (index 0) is the group's own kind — including the
/// collection-wide `Writing:` group, whose aliases already live in the global
/// registry — so only later `Writing:` sections are treated as item-level
/// overrides. Entries whose body is not a plain-name `:~>` alias are skipped.
fn collect_item_writing_overrides(sections: &[ProtoSection]) -> Vec<(String, String)> {
    let Some(appendix) = sections.iter().find(|section| section.label == "Appendix") else {
        return Vec::new();
    };
    appendix
        .arguments
        .iter()
        .filter_map(|argument| match argument {
            ProtoArgument::Group(group) if !group.sections.iter().any(|s| s.label == "as") => {
                group.sections.iter().find(|s| s.label == "writing")
            }
            _ => None,
        })
        .flat_map(|section| {
            let inline = section
                .inline_argument
                .as_deref()
                .and_then(strip_quoted_text);
            let dotted = section
                .arguments
                .iter()
                .filter_map(|argument| match argument {
                    ProtoArgument::Text(text) => strip_quoted_text(&text.text),
                    _ => None,
                });
            inline.into_iter().chain(dotted)
        })
        .filter_map(|text| writing_alias_override(&text))
        .collect()
}

fn person_heading_latex(kind: &str, sections: &[ProtoSection]) -> Option<String> {
    if kind != "Person" {
        return None;
    }

    let name = first_section_text(sections.iter().find(|section| section.label == "Person")?)?;
    render_documented_text_latex("called", &name)
}

/// Renders a heading-less theorem-like card's title from its `Documented:` forms.
///
/// Command-headed theorem-like items resolve their title through the command-signature
/// registry (like definitions); a heading-less `Axiom:`/`Theorem:`/`Conjecture:`
/// instead takes its name from `Documented:`.
fn theorem_like_heading_latex(
    kind: &str,
    heading: Option<&str>,
    sections: &[ProtoSection],
) -> Option<String> {
    const THEOREM_LIKE: [&str; 3] = ["Axiom", "Theorem", "Conjecture"];
    if !THEOREM_LIKE.contains(&kind) || heading.is_some() {
        return None;
    }

    let (called, written) = documented_title_forms(sections);
    let called_latex = called
        .as_deref()
        .and_then(|text| render_documented_text_latex("called", text));
    let written_latex = written
        .as_deref()
        .and_then(|text| render_documented_text_latex("written", text));

    match (called_latex, written_latex) {
        (Some(called), Some(written)) => Some(join_title_parts(&called, &written)),
        (called, written) => called.or(written),
    }
}

/// The `called:` and `written:` naming text from a group's `Documented:` sections.
///
/// A `written:` nested inside a `called:` group counts as the written form too, so
/// that both spellings of "documented with both forms" title a card the same way.
fn documented_title_forms(sections: &[ProtoSection]) -> (Option<String>, Option<String>) {
    let Some(documented) = sections.iter().find(|section| section.label == "Appendix") else {
        return (None, None);
    };

    let mut called = None;
    let mut written = None;
    let set_once = |slot: &mut Option<String>, section: &ProtoSection| {
        if slot.is_none() {
            *slot = first_section_text(section);
        }
    };

    for argument in &documented.arguments {
        let ProtoArgument::Group(group) = argument else {
            continue;
        };
        let Some(first) = group.sections.first() else {
            continue;
        };

        match first.label.as_str() {
            "called" => {
                set_once(&mut called, first);
                if let Some(nested) = group
                    .sections
                    .iter()
                    .find(|section| section.label == "written")
                {
                    set_once(&mut written, nested);
                }
            }
            "written" => set_once(&mut written, first),
            _ => continue,
        }
    }

    (called, written)
}

/// Renders a top-level `Topic:` heading as its human title: the explicit
/// `Documented:called:` override when present, otherwise the title-cased `#some.name`
/// heading (so `#real.analysis` renders as "Real Analysis").
fn topic_heading_latex(
    kind: &str,
    heading: Option<&str>,
    registry: &RenderRegistry,
) -> Option<String> {
    if kind != "Topic" {
        return None;
    }

    resolve_topic_heading_latex(heading, registry)
}

fn person_body_text(
    kind: &str,
    sections: &[ProtoSection],
    registry: &RenderRegistry,
) -> Option<String> {
    if kind != "Person" {
        return None;
    }

    sections
        .iter()
        .find(|section| section.label == "biography")
        .and_then(section_text)
        .map(|text| render_scoped_text_markdown(&unindent_text(&text), registry))
        .filter(|text| !text.trim().is_empty())
}

fn section_view(
    section: ProtoSection,
    type_info: Option<&DocumentTypeInfo>,
    registry: &RenderRegistry,
    context: SectionContext,
    group_heading: Option<&str>,
) -> SectionView {
    let row = section.metadata.row;
    let label = section.label;
    if context == SectionContext::Documented && label == "description" {
        return SectionView {
            label,
            inline_argument: Some("see above".to_string()),
            inline_latex: Some(r#"\langle\textrm{see above}\rangle"#.to_string()),
            inline_reference: None,
            inline_type_info: Vec::new(),
            arguments: Vec::new(),
        };
    }

    let without_local_aliases = (label == "aliases" && registry.has_local_aliases())
        .then(|| registry.without_local_aliases());
    let registry = without_local_aliases.as_ref().unwrap_or(registry);

    let inline_reference = section
        .inline_argument
        .as_deref()
        .and_then(|text| inline_reference_for_section(&label, text, registry));
    let inline_latex = if inline_reference.is_some() {
        None
    } else {
        section
            .inline_argument
            .as_deref()
            .and_then(|text| render_section_inline_latex(&label, text, group_heading, registry))
    };
    let render_kind = documented_render_kind(&label);

    SectionView {
        label: label.clone(),
        inline_argument: section.inline_argument,
        inline_latex,
        inline_reference,
        inline_type_info: type_entries_for_row(type_info, row),
        arguments: section
            .arguments
            .into_iter()
            .map(|argument| argument_view(argument, type_info, registry, &label, render_kind))
            .collect(),
    }
}

fn documented_render_kind(label: &str) -> Option<DocumentedRenderKind> {
    match label {
        "called" => Some(DocumentedRenderKind::Called),
        "written" | "forwardWritten" | "reverseWritten" => Some(DocumentedRenderKind::Written),
        _ => None,
    }
}

fn render_section_inline_latex(
    label: &str,
    text: &str,
    group_heading: Option<&str>,
    registry: &RenderRegistry,
) -> Option<String> {
    if label == "Refines"
        && let Some(latex) =
            group_heading.and_then(|heading| render_refines_section_latex(text, heading, registry))
    {
        return Some(latex);
    }

    if matches!(label, "for" | "converseOf" | "strictOf")
        && let Some(latex) = render_anonymous_binary_pattern_latex(text, registry)
    {
        return Some(latex);
    }

    if label == "by" && text.contains(',') {
        if let Some(latex) = render_formulation_latex(text, registry) {
            return Some(latex);
        }
        let parts = split_top_level_commas(text);
        if parts.len() > 1 {
            let rendered: Option<Vec<String>> = parts
                .into_iter()
                .map(|part| render_formulation_latex(part.trim(), registry))
                .collect();
            if let Some(rendered) = rendered {
                return Some(rendered.join(",\\ "));
            }
        }
    }

    documented_render_kind(label)
        .and_then(|kind| render_documented_template_argument(kind, text))
        .or_else(|| render_formulation_latex(text, registry))
}

fn split_top_level_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn is_person_reference_section(label: &str) -> bool {
    matches!(label, "author" | "authors" | "editor" | "discoverer")
}

fn inline_reference_for_section(
    label: &str,
    text: &str,
    registry: &RenderRegistry,
) -> Option<InlineReferenceView> {
    if matches!(label, "references" | "entry") {
        let source = strip_quoted_text(text).unwrap_or_else(|| text.trim().to_owned());
        let reference = parse_resource_header(&source).ok()?;
        let rendered = render_resource_reference(&reference, registry);
        return Some(InlineReferenceView {
            source,
            text: rendered.text,
            href: rendered.href,
            reference_key: rendered.reference_key,
        });
    }

    if is_person_reference_section(label) {
        let source = strip_quoted_text(text).unwrap_or_else(|| text.trim().to_owned());
        let rendered = render_person_reference(&source, registry)?;
        return Some(InlineReferenceView {
            source,
            text: rendered.text,
            href: None,
            reference_key: rendered.reference_key,
        });
    }

    None
}

/// Renders an anonymous binary property pattern (`_ + _`, `_ \.real.gt./ _`,
/// `_ \:subset:/ _`, `\divides{_, _}`, `f(_, _)`) using `\cdot` in the two
/// anonymous operand positions while honoring command `written:` templates.
fn render_anonymous_binary_pattern_latex(
    text: &str,
    registry: &RenderRegistry,
) -> Option<String> {
    if crate::frontend::formulation::parse_anonymous_binary_pattern(text).is_err() {
        return None;
    }
    let mut synthetic = String::with_capacity(text.len() + 24);
    let mut slot_index = 0usize;
    let mut prev_end = 0usize;
    for item in crate::frontend::formulation::lexer::Lexer::new(text) {
        let Ok((start, token, end)) = item else {
            return None;
        };
        if matches!(
            token,
            crate::frontend::formulation::token::Token::AnonymousPlaceholder
        ) {
            synthetic.push_str(&text[prev_end..start]);
            if slot_index == 0 {
                synthetic.push_str("mlgslotl");
            } else {
                synthetic.push_str("mlgslotr");
            }
            slot_index += 1;
            prev_end = end;
        }
    }
    if slot_index != 2 {
        return None;
    }
    synthetic.push_str(&text[prev_end..]);
    let rendered = render_formulation_latex(&synthetic, registry)?;
    Some(
        rendered
            .replace("mlgslotl", r"\cdot")
            .replace("mlgslotr", r"\cdot"),
    )
}

fn render_documented_template_argument(kind: DocumentedRenderKind, text: &str) -> Option<String> {
    let template = strip_quoted_text(text)?;
    let label = match kind {
        DocumentedRenderKind::Called => "called",
        DocumentedRenderKind::Written => "written",
    };

    render_documented_text_latex(label, &template)
}

fn page_view(kind: &str, sections: &[ProtoSection], registry: &RenderRegistry) -> Option<PageView> {
    if !matches!(kind, "Title" | "SectionTitle" | "SubsectionTitle" | "Text") {
        return None;
    }

    // Dedent by the common leading indent so a multi-line `Text:` value — whose
    // continuation lines are aligned under the opening `Text: "` — renders without
    // that alignment indent. This matters most for embedded code fences, where a
    // stray indent would otherwise be rendered as part of the fenced code.
    let text = sections
        .first()
        .and_then(section_text)
        .map(|text| unindent_text(&text))
        .unwrap_or_default();

    Some(PageView {
        kind: kind.to_string(),
        text: render_scoped_text_markdown(&text, registry),
    })
}

fn documented_description_text(group: &ProtoGroup) -> Option<String> {
    let descriptions = group
        .sections
        .iter()
        .find(|section| section.label == "Appendix")?
        .arguments
        .iter()
        .filter_map(|argument| match argument {
            ProtoArgument::Group(group) => group.sections.first(),
            _ => None,
        })
        .filter(|section| section.label == "description")
        .filter_map(section_text)
        .map(|text| unindent_text(&text))
        .filter(|text| !text.trim().is_empty())
        .collect::<Vec<_>>();

    if descriptions.is_empty() {
        None
    } else {
        Some(descriptions.join("\n\n"))
    }
}

fn section_text(section: &ProtoSection) -> Option<String> {
    first_section_text(section)
}

fn first_section_text(section: &ProtoSection) -> Option<String> {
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

fn unindent_text(input: &str) -> String {
    let mut lines = input
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(str::to_string)
        .collect::<Vec<_>>();

    while lines.first().is_some_and(|line| line.trim().is_empty()) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }

    let skip_unindented_first_line =
        lines.len() > 1 && lines.first().is_some_and(|line| leading_indent(line) == 0);
    let common_indent = lines
        .iter()
        .enumerate()
        .filter(|(index, line)| {
            !line.trim().is_empty() && !(skip_unindented_first_line && *index == 0)
        })
        .map(|(_, line)| leading_indent(line))
        .min()
        .unwrap_or(0);

    lines
        .into_iter()
        .map(|line| strip_leading_indent(&line, common_indent).to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn leading_indent(line: &str) -> usize {
    line.chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .count()
}

fn strip_leading_indent(line: &str, count: usize) -> &str {
    if count == 0 {
        return line;
    }

    let mut stripped = 0;
    for (index, character) in line.char_indices() {
        if stripped == count || !matches!(character, ' ' | '\t') {
            return &line[index..];
        }
        stripped += 1;
    }

    ""
}

fn strip_quoted_text(input: &str) -> Option<String> {
    let input = input.trim();
    if input.starts_with("\"\"\"") {
        if input.len() >= 6 && input[3..].ends_with("\"\"\"") {
            return Some(input[3..input.len() - 3].to_string());
        }
        return None;
    }
    if input.len() < 2 || !input.starts_with('"') || !input.ends_with('"') {
        return None;
    }

    Some(unescape_quoted_text(&input[1..input.len() - 1]))
}

fn argument_view(
    argument: ProtoArgument,
    type_info: Option<&DocumentTypeInfo>,
    registry: &RenderRegistry,
    section_label: &str,
    documented_render_kind: Option<DocumentedRenderKind>,
) -> ArgumentView {
    match argument {
        ProtoArgument::Formulation(formulation) => {
            let row = formulation.metadata.row;
            if matches!(section_label, "references" | "entry")
                && let Some(mut reference) = reference_argument_view(&formulation.text, registry)
            {
                if let ArgumentView::Reference { label, .. } = &mut reference {
                    *label = formulation.label;
                }
                return reference;
            }
            if is_person_reference_section(section_label)
                && let Some(mut reference) = person_argument_view(&formulation.text, registry)
            {
                if let ArgumentView::Reference { label, .. } = &mut reference {
                    *label = formulation.label;
                }
                return reference;
            }
            // A labeled specification `(.spec.)[:label:]` renders
            // as the inner `spec` with the labels shown as separate tags.
            let (spec_label, spec_ref_label, latex) =
                match split_labeled_formulation(&formulation.text) {
                    Some((just_label, ref_label, inner)) => (
                        just_label,
                        ref_label,
                        render_formulation_latex(inner, registry),
                    ),
                    None => (
                        None,
                        None,
                        render_formulation_latex(&formulation.text, registry),
                    ),
                };
            ArgumentView::Formulation {
                latex,
                label: formulation.label.or(spec_label),
                reference_label: spec_ref_label,
                text: formulation.text,
                type_info: type_entries_for_row(type_info, row),
            }
        }
        ProtoArgument::Text(text) => {
            if matches!(section_label, "references" | "entry")
                && let Some(mut reference) = reference_argument_view(&text.text, registry)
            {
                if let ArgumentView::Reference { label, .. } = &mut reference {
                    *label = text.label;
                }
                return reference;
            }
            if is_person_reference_section(section_label)
                && let Some(mut reference) = person_argument_view(&text.text, registry)
            {
                if let ArgumentView::Reference { label, .. } = &mut reference {
                    *label = text.label;
                }
                return reference;
            }
            // A collection-wide `Writing:` or appendix `writing:` alias is authored
            // as quoted text (its body may be arbitrary LaTeX), so render the alias
            // from the stripped contents rather than treating it as a documented template.
            let latex = if matches!(section_label, "Writing" | "writing") {
                strip_quoted_text(&text.text)
                    .as_deref()
                    .and_then(|inner| render_writing_alias_latex(inner, registry))
            } else {
                documented_render_kind
                    .and_then(|kind| render_documented_template_argument(kind, &text.text))
            };
            let label = text.label;
            let text = strip_quoted_text(&text.text).unwrap_or(text.text);
            ArgumentView::Text {
                text: render_scoped_text_markdown(&text, registry),
                latex,
                label,
            }
        }
        ProtoArgument::Group(group) => ArgumentView::Group {
            heading: group.heading,
            sections: group
                .sections
                .into_iter()
                .map(|section| {
                    let context = if section_label == "Appendix" {
                        SectionContext::Documented
                    } else {
                        SectionContext::Default
                    };
                    section_view(section, type_info, registry, context, None)
                })
                .collect(),
        },
    }
}

fn type_entries_for_row(type_info: Option<&DocumentTypeInfo>, row: usize) -> Vec<TypeEntryView> {
    type_info
        .and_then(|info| info.get(&row))
        .into_iter()
        .flatten()
        .map(type_entry_view)
        .collect()
}

fn type_entry_view(entry: &TypeEntry) -> TypeEntryView {
    TypeEntryView {
        depth: entry.depth,
        text: entry.text.clone(),
        types: entry.types.clone(),
    }
}

fn reference_argument_view(text: &str, registry: &RenderRegistry) -> Option<ArgumentView> {
    let source = strip_quoted_text(text).unwrap_or_else(|| text.trim().to_owned());
    let reference = parse_resource_header(&source).ok()?;
    let rendered = render_resource_reference(&reference, registry);
    Some(ArgumentView::Reference {
        source,
        text: rendered.text,
        href: rendered.href,
        reference_key: rendered.reference_key,
        label: None,
    })
}

fn person_argument_view(text: &str, registry: &RenderRegistry) -> Option<ArgumentView> {
    let source = strip_quoted_text(text).unwrap_or_else(|| text.trim().to_owned());
    let rendered = render_person_reference(&source, registry)?;
    Some(ArgumentView::Reference {
        source,
        text: rendered.text,
        href: None,
        reference_key: rendered.reference_key,
        label: None,
    })
}

/// Splits a labeled specification `(.spec.)[:label:]` or `(spec)[:label:]`
/// into its label and inner `spec` source. Returns `None` when `text` is not a labeled specification.
fn split_labeled_formulation(text: &str) -> Option<(Option<String>, Option<String>, &str)> {
    let trimmed = text.trim();
    let body = trimmed.strip_suffix(":]")?;
    let open_idx = body.rfind("[:")?;
    let label = body[open_idx + 2..].trim();
    if label.is_empty() || label.contains(',') {
        return None;
    }
    let rest = body[..open_idx].trim();
    if rest.ends_with(":]") || rest.ends_with(":)") {
        return None;
    }
    let inner = rest
        .strip_prefix("(.")
        .and_then(|r| r.strip_suffix(".)"))
        .or_else(|| rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')))?;
    Some((Some(label.to_string()), None, inner.trim()))
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::build_collection_view;
    use crate::backend::view::model::InlineReferenceView;
    use crate::backend::view::render::definition_reference_keys_for_heading;
    use crate::backend::view::ArgumentView;
    use crate::events::EventLog;
    use crate::frontend::{
        ParsedSourceFile, SourceFileViewMetadata, parse_document, top_level_item_ids,
    };
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    // Distinguishes concurrently-created test directories whose nanosecond
    // timestamps could otherwise collide under parallel test execution.
    static NEXT_TEST_DIR_ID: AtomicUsize = AtomicUsize::new(0);

    /// Builds a one-file collection at `root` and returns its view title.
    fn collection_view_title_at(root: &Path) -> String {
        let content = root.join("content");
        let file = content.join("sets.mlg");
        let source = "[\\set]\nDeclares: S\nAppendix:\n. called: \"set\"\n";

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();

        build_collection_view(root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view")
            .title
    }

    #[test]
    fn collection_title_comes_from_the_config_name() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("mlg.json"),
            r#"{"name": "Real Analysis", "version": "1"}"#,
        )
        .unwrap();

        assert_eq!(collection_view_title_at(&root), "Real Analysis");
    }

    #[test]
    fn collection_title_falls_back_to_the_directory_name() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();

        // No mlg.json at all.
        assert_eq!(collection_view_title_at(&root), "repo");

        // An mlg.json whose name is blank is treated the same as none.
        fs::write(root.join("mlg.json"), r#"{"name": "   ", "version": "1"}"#).unwrap();
        assert_eq!(collection_view_title_at(&root), "repo");
    }

    #[test]
    fn builds_a_collection_view_from_valid_files() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("sets.mlg");
        let source = "[\\set]\nDeclares: S\nAppendix:\n. called:\n  . \"set\"\n";

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        assert_eq!(view.title, "repo");
        assert_eq!(view.files.len(), 1);
        assert_eq!(view.files[0].path, "content/sets.mlg");
        assert_eq!(view.files[0].items[0].kind, "Declares");
        assert_eq!(view.files[0].items[0].definition_keys, vec!["5c736574"]);
        assert_eq!(view.files[0].items[0].source, source.trim_end());
        assert_eq!(
            view.files[0].items[0].heading_latex,
            Some(r"\textrm{set}".to_string())
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn preserves_directed_relation_endpoints_in_the_view() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("relations.mlg");
        let source = r##"Relation:
from: "#source"
to: "#destination"
specifies: "A directed relationship."
"##;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let item = &view.files[0].items[0];
        assert_eq!(item.kind, "Relation");
        assert_eq!(
            item.sections
                .iter()
                .map(|section| section.label.as_str())
                .collect::<Vec<_>>(),
            ["Relation", "from", "to", "specifies"]
        );
        assert_eq!(
            item.sections[1].inline_argument.as_deref(),
            Some(r##""#source""##)
        );
        assert_eq!(
            item.sections[2].inline_argument.as_deref(),
            Some(r##""#destination""##)
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_let_clause_groups() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("logic.mlg");
        let source = r#"[\property]
States:
that:
. let: n "in" X
  where: n = n
  then: n = n
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let that = view.files[0].items[0]
            .sections
            .iter()
            .find(|section| section.label == "that")
            .expect("expected that section");
        let ArgumentView::Group { sections, .. } = &that.arguments[0] else {
            panic!("expected rendered let group");
        };
        assert_eq!(
            sections
                .iter()
                .map(|section| section.label.as_str())
                .collect::<Vec<_>>(),
            ["let", "where", "then"]
        );
        assert_eq!(sections[0].inline_argument.as_deref(), Some("n \"in\" X"));
        assert!(sections[0].inline_latex.is_some());
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_refines_argument_with_heading_implied_base_type() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("groups.mlg");
        let source = r#"[\group]
Declares: G
Appendix:
. called: "group"

[\(finite)::group]
Refines: G ::= (X, *, e)
Appendix:
. adjective: "finite"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let refines = &view.files[0].items[1].sections[0];
        assert_eq!(refines.label, "Refines");
        assert_eq!(
            refines.inline_latex.as_deref(),
            Some(
                r#"\htmlData{mlg-ref=5c67726f7570}{G ::= \left(X, \ast, e\right) \textrm{ is } \textrm{group}}"#
            )
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_documented_called_and_written_text_in_view_details() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("sets.mlg");
        let source = r#"[\membership]
Declares: X
Appendix:
. called: "membership of $x_?$ in $X?$"
. written: "x_? \in X?"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");
        let documented = view.files[0].items[0]
            .sections
            .iter()
            .find(|section| section.label == "Appendix")
            .expect("expected Appendix section");
        let ArgumentView::Group { sections, .. } = &documented.arguments[0] else {
            panic!("expected called group");
        };
        assert_eq!(
            sections[0].inline_latex,
            Some(r#"\textrm{membership of }x\textrm{ in }X"#.to_string())
        );
        let ArgumentView::Group { sections, .. } = &documented.arguments[1] else {
            panic!("expected written group");
        };
        assert_eq!(sections[0].inline_latex, Some(r#"x \in X"#.to_string()));
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_documented_description_as_dedented_prose_before_card() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("sets.mlg");
        let source = r#"[\set]
Declares: X
Appendix:
. called: "set"
. description: "Some text
                          Some indented text
                          \[
                              \some.math
                          \]
                          "
Id: "11111111-1111-4111-8111-111111111111"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        assert_eq!(view.files[0].items.len(), 2);
        assert_eq!(
            view.files[0].items[0].id,
            "11111111-1111-4111-8111-111111111111-description"
        );
        assert_eq!(view.files[0].items[0].kind, "Text");
        assert_eq!(
            view.files[0].items[0]
                .page
                .as_ref()
                .map(|page| page.text.as_str()),
            Some("Some text\nSome indented text\n\\[\n    \\some.math\n\\]")
        );

        assert_eq!(
            view.files[0].items[1].description_text.as_deref(),
            Some("Some text\nSome indented text\n\\[\n    \\some.math\n\\]")
        );

        let documented = view.files[0].items[1]
            .sections
            .iter()
            .find(|section| section.label == "Appendix")
            .expect("expected Appendix section");
        let ArgumentView::Group { sections, .. } = &documented.arguments[1] else {
            panic!("expected description group");
        };
        assert_eq!(sections[0].label, "description");
        assert_eq!(sections[0].inline_argument.as_deref(), Some("see above"));
        assert_eq!(
            sections[0].inline_latex.as_deref(),
            Some(r#"\langle\textrm{see above}\rangle"#)
        );
        assert!(sections[0].arguments.is_empty());
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_person_name_as_title_and_biography_as_card_text() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("people.mlg");
        let source = r#"[@ada.lovelace]
Person: "Ada Lovelace"
biography: "Known for notes on the Analytical Engine.

Worked with $Babbage$."
Id: "11111111-1111-4111-8111-111111111111"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");
        let person = &view.files[0].items[0];

        assert_eq!(person.kind, "Person");
        assert_eq!(
            person.heading_latex.as_deref(),
            Some(r#"\textrm{Ada Lovelace}"#)
        );
        assert_eq!(
            person.body_text.as_deref(),
            Some("Known for notes on the Analytical Engine.\n\nWorked with $Babbage$.")
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_topic_heading_from_dotted_path_and_called_override() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("topics.mlg");
        let source = r#"[#complex.analysis]
Topic: "Analysis over the complex numbers."
Id: "11111111-1111-4111-8111-111111111111"

[#real.analysis]
Topic: "Analysis over the real numbers."
Appendix:
. called: "Real Variable Theory"
Id: "22222222-2222-4222-8222-222222222222"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        // Without a `Documented:called:`, the dotted heading is title-cased.
        let title_cased = &view.files[0].items[0];
        assert_eq!(title_cased.kind, "Topic");
        assert_eq!(
            title_cased.heading_latex.as_deref(),
            Some(r#"\textrm{Complex Analysis}"#)
        );

        // With a `Documented:called:`, that text overrides the title.
        let with_called = &view.files[0].items[1];
        assert_eq!(
            with_called.heading_latex.as_deref(),
            Some(r#"\textrm{Real Variable Theory}"#)
        );

        assert!(!event_log.has_errors());
    }

    #[test]
    fn links_resolved_command_references_to_definition_keys() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("sets.mlg");
        let source = r#"[\set]
Declares: X
Appendix:
. called: "set"


[\nonempty.set]
Declares: X is \set
Appendix:
. called: "non-empty set"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");
        let declares = &view.files[0].items[1].sections[0];

        assert_eq!(view.files[0].items[0].definition_keys, vec!["5c736574"]);
        assert_eq!(
            declares.inline_latex,
            Some(r#"\htmlData{mlg-ref=5c736574}{X \textrm{ is } \textrm{set}}"#.to_string())
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_headings_for_states_and_theorem_like_cards() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("logic.mlg");
        let source = r#"[A \.and./ B]
States:
that:
. allOf:
  . A
  . B
Appendix:
. written: "A? \text{ and } B?"


[\axiom.of.choice]
Axiom:
then: X = X
Appendix:
. called: "axiom of choice"


[\axiom.of.unordered.pair]
Axiom:
then: X = X
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        assert!(!event_log.has_errors());
        assert_eq!(
            view.files[0].items[0].heading_latex,
            Some(r#"A \text{ and } B"#.to_string())
        );
        assert_eq!(
            view.files[0].items[1].heading_latex,
            Some(r#"\textrm{axiom of choice}"#.to_string())
        );
        assert_eq!(
            view.files[0].items[2].heading_latex,
            Some(r#"\textrm{Axiom of Unordered Pair}"#.to_string())
        );
    }

    #[test]
    fn separates_proof_source_and_renders_later_writing_and_references() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("proof.mlg");
        let source = r#"Theorem:
given: x is \natural
then: x = x
Proof:
. "Because {.x = x.}; see $book.ref."
Appendix:
. called: "reflexivity"
. writing:
  . "x :~> \xi"
. references:
  . $book.ref
Id: "11111111-1111-4111-8111-111111111111"


[$book.ref]
Resource:
. title: "Real Analysis"
. author: "Royden"
. url: "https://example.com/book.pdf"
Id: "22222222-2222-4222-8222-222222222222"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");
        let theorem = &view.files[0].items[0];

        assert_eq!(
            theorem.proof_text.as_deref(),
            Some(
                "Because $\\xi = \\xi$; see [Real Analysis (Royden)](https://example.com/book.pdf)."
            )
        );
        assert_eq!(
            theorem.proof_source.as_deref(),
            Some("Proof:\n. \"Because {.x = x.}; see $book.ref.\"")
        );
        assert!(
            theorem
                .sections
                .iter()
                .all(|section| section.label != "Proof")
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_heading_less_theorem_like_called_as_title() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("thm.mlg");
        let source = r#"Theorem:
given: a is \\expression
then: a = a
Appendix:
. called: "Commutativity"
Id: "11111111-1111-4111-8111-111111111111"


Theorem:
then: X = X
Id: "22222222-2222-4222-8222-222222222222"


Conjecture:
then: Y = Y
Appendix:
. called: "Twin prime conjecture"
Id: "33333333-3333-4333-8333-333333333333"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        // A heading-less theorem-like takes its title from Documented:called:.
        assert_eq!(
            view.files[0].items[0].heading_latex,
            Some(r#"\textrm{Commutativity}"#.to_string())
        );
        // With no called:, a heading-less theorem-like has no title.
        assert_eq!(view.files[0].items[1].heading_latex, None);
        assert_eq!(
            view.files[0].items[2].heading_latex,
            Some(r#"\textrm{Twin prime conjecture}"#.to_string())
        );
    }

    #[test]
    fn titles_a_heading_less_theorem_like_with_both_documented_forms() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("thm.mlg");
        let source = r#"Theorem:
then: X = X
Appendix:
. called: "Reflexivity"
. written: "X = X"
Id: "11111111-1111-4111-8111-111111111111"


Theorem:
then: Y = Y
Appendix:
. written: "Y = Y"
. called: "Reflexivity again"
Id: "22222222-2222-4222-8222-222222222222"


Theorem:
then: Z = Z
Appendix:
. written: "Z = Z"
Id: "33333333-3333-4333-8333-333333333333"


Theorem:
then: W = W
Appendix:
. called: "Nested"
  written:
  . "W = W"
Id: "44444444-4444-4444-8444-444444444444"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        // Both forms present: the title shows `<called>: <written>`.
        assert_eq!(
            view.files[0].items[0].heading_latex,
            Some(r#"\textrm{Reflexivity}\quad\htmlClass{mlg-title-written}{X = X}"#.to_string())
        );
        // The same order holds when `written:` is listed first.
        assert_eq!(
            view.files[0].items[1].heading_latex,
            Some(
                r#"\textrm{Reflexivity again}\quad\htmlClass{mlg-title-written}{Y = Y}"#
                    .to_string()
            )
        );
        // Only a written form: the title is that form alone, with no separator.
        assert_eq!(
            view.files[0].items[2].heading_latex,
            Some(r#"Z = Z"#.to_string())
        );
        // A `written:` nested inside `called:` pairs with it just the same.
        assert_eq!(
            view.files[0].items[3].heading_latex,
            Some(r#"\textrm{Nested}\quad\htmlClass{mlg-title-written}{W = W}"#.to_string())
        );
    }

    #[test]
    fn builds_page_items_for_outline_and_text_groups() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("intro.mlg");
        let source = r#"Title: "Foundations"

SectionTitle: "Sets"

Text: "First paragraph

Second paragraph with $x \in X$."
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        assert!(!event_log.has_errors());
        assert_eq!(
            view.files[0].items[0]
                .page
                .as_ref()
                .map(|page| page.text.as_str()),
            Some("Foundations")
        );
        assert_eq!(
            view.files[0].items[1]
                .page
                .as_ref()
                .map(|page| page.kind.as_str()),
            Some("SectionTitle")
        );
        assert_eq!(
            view.files[0].items[1]
                .page
                .as_ref()
                .map(|page| page.text.as_str()),
            Some("Sets")
        );
        assert_eq!(
            view.files[0].items[2]
                .page
                .as_ref()
                .map(|page| page.text.as_str()),
            Some("First paragraph\n\nSecond paragraph with $x \\in X$.")
        );
    }

    #[test]
    fn dedents_a_text_page_so_an_embedded_code_fence_has_no_alignment_indent() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("intro.mlg");
        // The `Text:` value's continuation lines are aligned under the opening
        // `Text: "` (seven-space indent). Rendering must dedent by that common
        // amount so the embedded ```` ```mlg ```` fence is flush-left, not indented.
        let source = "Text: \"The Declares: construct is used to specify an abstract concept, called a\n       type in other languages. To start, we specify that a set is an type.\n       We'll expand on it as we continue.\n\n       ```mlg\n       [\\set]\n       Declares: X\n       Documented:\n       . called: \\\"set\\\"\n       Id: \\\"a0759217-e1f6-412c-982a-0038cd17a3a1\\\"\n       ```\n       \"\nId: \"e798d1a3-1029-44f3-8b92-d794cbb6596c\"\n";

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let expected = "The Declares: construct is used to specify an abstract concept, called a\n\
                        type in other languages. To start, we specify that a set is an type.\n\
                        We'll expand on it as we continue.\n\n\
                        ```mlg\n\
                        [\\set]\n\
                        Declares: X\n\
                        Documented:\n\
                        . called: \"set\"\n\
                        Id: \"a0759217-e1f6-412c-982a-0038cd17a3a1\"\n\
                        ```";
        assert_eq!(
            view.files[0].items[0]
                .page
                .as_ref()
                .map(|page| page.text.as_str()),
            Some(expected)
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_writing_groups_as_latex_mapping_items() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("writing.mlg");
        let source = r#"Writing:
. "alpha :~> \alpha"
. "Gamma :~> \Gamma"
Id: "11111111-1111-4111-8111-111111111111"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        assert!(!event_log.has_errors());
        assert_eq!(view.files[0].items.len(), 1);
        assert_eq!(view.files[0].items[0].kind, "Writing");
        let writing = &view.files[0].items[0].sections[0];
        assert_eq!(writing.label, "Writing");
        match &writing.arguments[0] {
            ArgumentView::Text { latex, text, .. } => {
                assert_eq!(text, r#"alpha :~> \alpha"#);
                assert_eq!(
                    latex.as_deref(),
                    Some(r#"\textrm{alpha} \mathrel{:\!\rightsquigarrow} \alpha"#)
                );
            }
            other => panic!("expected text argument, got {other:?}"),
        }
        match &writing.arguments[1] {
            ArgumentView::Text { latex, text, .. } => {
                assert_eq!(text, r#"Gamma :~> \Gamma"#);
                assert_eq!(
                    latex.as_deref(),
                    Some(r#"\textrm{Gamma} \mathrel{:\!\rightsquigarrow} \Gamma"#)
                );
            }
            other => panic!("expected text argument, got {other:?}"),
        }
    }

    #[test]
    fn item_writing_section_overrides_global_writing_aliases() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("writing.mlg");
        let source = r#"Writing:
. "pi :~> \pi"
Id: "11111111-1111-4111-8111-111111111111"


[\my.op]
Declares: X
satisfies:
. pi = pi
Appendix:
. writing:
  . "pi :~> \varpi"
Id: "22222222-2222-4222-8222-222222222222"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        // The `Declares:` card is the second item; its `satisfies:` clause uses the
        // item-level `pi :~> \varpi` override rather than the global `pi :~> \pi`.
        let declares = &view.files[0].items[1];
        assert_eq!(declares.kind, "Declares");
        let satisfies = declares
            .sections
            .iter()
            .find(|section| section.label == "satisfies")
            .expect("expected a satisfies section");
        match &satisfies.arguments[0] {
            ArgumentView::Formulation { latex, .. } => {
                assert_eq!(latex.as_deref(), Some(r#"\varpi = \varpi"#));
            }
            other => panic!("expected formulation argument, got {other:?}"),
        }
    }

    #[test]
    fn renders_labeled_formulation_and_text_arguments() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("labeled.mlg");
        let source = r#"[\test]
Theorem:
forAll:
. [somelabel]: x is \real
then:
. [abc]: x > 0
Appendix:
. overview:
  . [mytext]: "A labeled prose description."
Id: "11111111-1111-4111-8111-111111111111"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let theorem = &view.files[0].items[0];
        let for_all = theorem
            .sections
            .iter()
            .find(|section| section.label == "forAll")
            .expect("expected a forAll section");
        match &for_all.arguments[0] {
            ArgumentView::Formulation { label, text, .. } => {
                assert_eq!(label.as_deref(), Some("somelabel"));
                assert_eq!(text, r#"x is \real"#);
            }
            other => panic!("expected formulation argument, got {other:?}"),
        }

        let then = theorem
            .sections
            .iter()
            .find(|section| section.label == "then")
            .expect("expected a then section");
        match &then.arguments[0] {
            ArgumentView::Formulation { label, text, .. } => {
                assert_eq!(label.as_deref(), Some("abc"));
                assert_eq!(text, "x > 0");
            }
            other => panic!("expected formulation argument, got {other:?}"),
        }

        let documented = theorem
            .sections
            .iter()
            .find(|section| section.label == "Appendix")
            .expect("expected an Appendix section");
        let ArgumentView::Group { sections, .. } = &documented.arguments[0] else {
            panic!("expected overview group");
        };
        let overview = sections
            .iter()
            .find(|section| section.label == "overview")
            .expect("expected overview section");
        match &overview.arguments[0] {
            ArgumentView::Text { label, text, .. } => {
                assert_eq!(label.as_deref(), Some("mytext"));
                assert_eq!(text, "A labeled prose description.");
            }
            other => panic!("expected text argument, got {other:?}"),
        }
    }

    #[test]
    fn resolves_resource_references_and_pdf_page_offsets() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("references.mlg");
        let source = r#"Theorem:
then: x = x
Appendix:
. references:
  . "$royden.real.analysis"
  . "$royden.real.analysis:page{4}"
Id: "fb5d306e-e1ed-4970-ba0e-03884d28ae7b"


[$royden.real.analysis]
Resource:
. title: "Real Analysis"
. author: "Royden"
. offset: "3"
. url: "https://example.com/royden.pdf"
Id: "32dd9150-8f43-46ee-aa6c-97809fc9ea8d"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let appendix = view.files[0].items[0]
            .sections
            .iter()
            .find(|section| section.label == "Appendix")
            .expect("expected Appendix section");
        let ArgumentView::Group {
            sections: ref_sections,
            ..
        } = &appendix.arguments[0]
        else {
            panic!("expected references group");
        };
        let references = &ref_sections[0];
        assert_eq!(references.arguments.len(), 2);
        let expected_key =
            definition_reference_keys_for_heading(Some("$royden.real.analysis"))[0].clone();
        assert_eq!(
            view.files[0].items[1].definition_keys,
            vec![expected_key.clone()]
        );
        assert_eq!(
            references.arguments[0],
            ArgumentView::Reference {
                source: "$royden.real.analysis".to_string(),
                text: "Real Analysis (Royden)".to_string(),
                href: Some("https://example.com/royden.pdf".to_string()),
                reference_key: Some(expected_key.clone()),
                label: None,
            }
        );
        assert_eq!(
            references.arguments[1],
            ArgumentView::Reference {
                source: "$royden.real.analysis:page{4}".to_string(),
                text: "Real Analysis (Royden)".to_string(),
                href: Some("https://example.com/royden.pdf#page=6".to_string()),
                reference_key: Some(expected_key),
                label: None,
            }
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn renders_part_chapter_section_and_offset_resource_parameters() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("references.mlg");
        let source = r#"Theorem:
then: x = x
Appendix:
. references:
  . $some.book:part{1}:chapter{2}:section{1.4}
  . $some.book:section{3}:page{4}:offset{5}
Id: "fb5d306e-e1ed-4970-ba0e-03884d28ae7b"


[$some.book]
Resource:
. title: "Real Analysis"
. author: "Royden"
. offset: "3"
. url: "https://example.com/royden.pdf"
Id: "32dd9150-8f43-46ee-aa6c-97809fc9ea8d"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let appendix = view.files[0].items[0]
            .sections
            .iter()
            .find(|section| section.label == "Appendix")
            .expect("expected Appendix section");
        let ArgumentView::Group {
            sections: ref_sections,
            ..
        } = &appendix.arguments[0]
        else {
            panic!("expected references group");
        };
        let references = &ref_sections[0];
        assert_eq!(references.arguments.len(), 2);
        let expected_key = definition_reference_keys_for_heading(Some("$some.book"))[0].clone();
        assert_eq!(
            references.arguments[0],
            ArgumentView::Reference {
                source: "$some.book:part{1}:chapter{2}:section{1.4}".to_string(),
                text: "Real Analysis (Royden), Part 1, Ch. 2, §1.4".to_string(),
                href: Some("https://example.com/royden.pdf".to_string()),
                reference_key: Some(expected_key.clone()),
                label: None,
            }
        );
        assert_eq!(
            references.arguments[1],
            ArgumentView::Reference {
                source: "$some.book:section{3}:page{4}:offset{5}".to_string(),
                text: "Real Analysis (Royden), §3".to_string(),
                href: Some("https://example.com/royden.pdf#page=8".to_string()),
                reference_key: Some(expected_key),
                label: None,
            }
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn links_person_cards_from_resource_authors_and_discoverers() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("people.mlg");
        let source = r#"[@emmy.noether]
Person: "Emmy Noether"
biography: "Pioneer of abstract algebra."
Id: "11111111-1111-4111-8111-111111111111"


[$noether.book]
Resource:
. title: "Abstract Algebra"
. author: "Emmy Noether"
Id: "22222222-2222-4222-8222-222222222222"


[\sample.theorem]
Theorem:
then: x = x
Appendix:
. called: "Sample Theorem"
. discoverer: "@emmy.noether"
. references:
  . for: (:step:)
    entry: $noether.book
Id: "33333333-3333-4333-8333-333333333333"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");

        let person_key = definition_reference_keys_for_heading(Some("@emmy.noether"))[0].clone();
        let resource_key = definition_reference_keys_for_heading(Some("$noether.book"))[0].clone();

        // Person and Resource cards expose definition_keys for inline lookup.
        assert_eq!(
            view.files[0].items[0].definition_keys,
            vec![person_key.clone()]
        );
        assert_eq!(
            view.files[0].items[1].definition_keys,
            vec![resource_key.clone()]
        );

        // Resource card's inline `author:` resolves to the Person card.
        let resource_sec = &view.files[0].items[1].sections[0];
        let ArgumentView::Group {
            sections: author_secs,
            ..
        } = &resource_sec.arguments[1]
        else {
            panic!("expected author group");
        };
        assert_eq!(
            author_secs[0].inline_reference,
            Some(InlineReferenceView {
                source: "Emmy Noether".to_string(),
                text: "Emmy Noether".to_string(),
                href: None,
                reference_key: Some(person_key.clone()),
            })
        );

        // Theorem's Appendix `discoverer:` resolves `@emmy.noether` to "Emmy Noether"
        // with the Person card key, and scoped `entry: $noether.book` resolves to the Resource key.
        let appendix = view.files[0].items[2]
            .sections
            .iter()
            .find(|s| s.label == "Appendix")
            .expect("expected Appendix");
        let ArgumentView::Group {
            sections: disc_secs,
            ..
        } = &appendix.arguments[1]
        else {
            panic!("expected discoverer group");
        };
        assert_eq!(
            disc_secs[0].inline_reference,
            Some(InlineReferenceView {
                source: "@emmy.noether".to_string(),
                text: "Emmy Noether".to_string(),
                href: None,
                reference_key: Some(person_key),
            })
        );
        let ArgumentView::Group {
            sections: refs_secs,
            ..
        } = &appendix.arguments[2]
        else {
            panic!("expected references group");
        };
        let ArgumentView::Group {
            sections: for_entry_secs,
            ..
        } = &refs_secs[0].arguments[0]
        else {
            panic!("expected for/entry group");
        };
        let entry_sec = for_entry_secs
            .iter()
            .find(|s| s.label == "entry")
            .expect("expected entry section");
        assert_eq!(
            entry_sec.inline_reference,
            Some(InlineReferenceView {
                source: "$noether.book".to_string(),
                text: "Abstract Algebra (Emmy Noether)".to_string(),
                href: None,
                reference_key: Some(resource_key),
            })
        );
        assert!(!event_log.has_errors());
    }

    #[test]
    fn splits_labeled_formulations_with_justification_and_reference_labels() {
        use super::split_labeled_formulation;

        assert_eq!(
            split_labeled_formulation("(.x is \\set.)[:1:]"),
            Some((Some("1".to_string()), None, "x is \\set"))
        );
        // Multi-labels with commas and chained labels are rejected
        assert_eq!(split_labeled_formulation("(x > 0)[:l1, l2:]"), None);
        assert_eq!(split_labeled_formulation("(x > 0)[:1:][:2:]"), None);

        // (:...:) is no longer a trailing label on formulations
        assert_eq!(split_labeled_formulation("(.x is \\set.)(:2:)"), None);
        assert_eq!(split_labeled_formulation("(x > 0)[:1:](:2:)"), None);
        assert_eq!(split_labeled_formulation("(x > 0)(:2:)[:1:]"), None);
    }

    #[test]
    fn renders_item_local_aliases_overriding_global_commands_and_applying_written_templates() {
        let temp_dir = TestDir::new();
        let root = temp_dir.path().join("repo");
        let content = root.join("content");
        let file = content.join("sets.mlg");
        let source = r#"[\set]
Declares: S
Appendix:
. called: "set"
Id: "11111111-1111-4111-8111-111111111111"


[A \.set.minus./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \setminus B?"
Id: "22222222-2222-4222-8222-222222222222"


[A \.set.union./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \cup B?"
Id: "33333333-3333-4333-8333-333333333333"


[A \.set.intersect./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \cap B?"
Id: "44444444-4444-4444-8444-444444444444"


[A \.cap./ B]
Defines: C is \set
when: A, B is \set
Appendix:
. written: "A? \sqcap B?"
Id: "55555555-5555-4555-8555-555555555555"


[\comp{x}]
Defines: y is \set
when: x is \set
Appendix:
. written: "x?^{c}"
Id: "55555555-5555-4555-8555-555555555556"


[\de.morgans.laws]
Theorem:
given: A, B, C is \my.set
then:
. A - (B \.cup./ C) = (A - B) \.cap./ (A - C)
. (A \.cup./ B) \.cup./ C = A \.cup./ (B \.cup./ C)
. (A - B) - C = f(-A)
Appendix:
. aliases:
  . alias: \my.set :=> \set
  . alias: A - B :=> A \.set.minus./ B
  . alias: A \.cup./ B :=> A \.set.union./ B
  . alias: A \.cap./ B :=> A \.set.intersect./ B
  . alias: -x :=> \comp{x}
  . alias: f(x) :=> \comp{x}
Id: "66666666-6666-4666-8666-666666666666"


Theorem:
given: A, B is \set
then: A - B = A \.cap./ B
Appendix:
. aliases:
  . alias: A - B :=> A \.set.minus./ B
    written: "A? \ominus B?"
Id: "77777777-7777-4777-8777-777777777777"
"#;

        fs::create_dir_all(&content).unwrap();
        fs::write(&file, source).unwrap();

        let mut parse_log = EventLog::new();
        let document = parse_document(source, &mut parse_log);
        assert!(!parse_log.has_errors(), "{:#?}", parse_log.events());
        let parsed_file = ParsedSourceFile {
            path: file,
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        };
        let mut event_log = EventLog::new();
        let view = build_collection_view(&root, &[parsed_file], &[], &[], &mut event_log)
            .expect("expected view");
        assert!(!event_log.has_errors(), "{:#?}", event_log.events());

        let de_morgan = &view.files[0].items[6];
        let given = de_morgan
            .sections
            .iter()
            .find(|s| s.label == "given")
            .unwrap();
        assert!(
            given
                .inline_latex
                .as_deref()
                .is_some_and(|l| l.contains(r"\textrm{set}") && !l.contains("my.set")),
            "expected local type alias \\my.set to render via \\set, got {:?}",
            given.inline_latex
        );

        let then_sec = de_morgan
            .sections
            .iter()
            .find(|s| s.label == "then")
            .unwrap();
        let ArgumentView::Formulation {
            latex: Some(law1), ..
        } = &then_sec.arguments[0]
        else {
            panic!("expected rendered first De Morgan law");
        };
        assert!(
            law1.contains(r"\cup") && law1.contains(r"\cap") && !law1.contains(r"\sqcap"),
            "expected local \\.cup./ and \\.cap./ to expand and override global \\.cap./, got {law1}"
        );
        assert!(
            !law1.contains(r"\backslash"),
            "expected no fallback \\backslash in rendered law, got {law1}"
        );
        assert_eq!(
            law1.matches(r"\setminus").count(),
            3,
            "expected `A - B` to render via `\\.set.minus./`'s written `\\setminus`, got {law1}"
        );

        let ArgumentView::Formulation {
            latex: Some(nested),
            ..
        } = &then_sec.arguments[1]
        else {
            panic!("expected rendered nested union law");
        };
        assert_eq!(
            nested.matches(r"\cup").count(),
            4,
            "expected all four nested \\.cup./ occurrences to expand to \\cup, got {nested}"
        );

        let ArgumentView::Formulation {
            latex: Some(nested_ops),
            ..
        } = &then_sec.arguments[2]
        else {
            panic!("expected rendered nested operator/function aliases");
        };
        assert_eq!(
            nested_ops.matches(r"\setminus").count(),
            2,
            "expected nested `(A - B) - C` to render both minuses as \\setminus, got {nested_ops}"
        );
        assert_eq!(
            nested_ops.matches(r"^{c}").count(),
            2,
            "expected `f(-A)` to render both prefix `-` and function `f` via `\\comp`'s written `^{{c}}`, got {nested_ops}"
        );

        // Second theorem has explicit `written:` on `-` (overrides RHS rendering) and does NOT inherit `\.cap./` alias.
        let second = &view.files[0].items[7];
        let second_then = second
            .sections
            .iter()
            .find(|s| s.label == "then")
            .unwrap();
        let second_latex = second_then
            .inline_latex
            .as_deref()
            .expect("expected rendered second theorem");
        assert!(
            second_latex.contains(r"\ominus") && second_latex.contains(r"\sqcap"),
            "expected explicit written `\\ominus` on `-` and global \\.cap./ in second theorem, got {second_latex}"
        );
    }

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
                "mlg-view-builder-test-{}-{}-{}",
                std::process::id(),
                unique,
                id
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
}
