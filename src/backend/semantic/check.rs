use super::*;
use std::collections::HashSet;

pub(super) struct DefinitionItem<'a> {
    kind: DefinitionKind,
    heading: &'a CommandHeader,
    documented: Option<&'a DocumentedSection>,
}

impl<'a> DefinitionItem<'a> {
    pub(super) fn heading(&self) -> &'a CommandHeader {
        self.heading
    }
}

pub fn check_documents(files: &[ParsedSourceFile], event_log: &mut EventLog) {
    check_documents_collecting_type_info(files, event_log, None);
}

/// Runs the semantic checks and, when `type_info_for` names one of `files`,
/// also returns the types resolved for that file's lines.
///
/// The type information falls out of the same walk that produces diagnostics, so
/// a caller that wants both — the language server on save, for instance — pays
/// for one pass rather than two.
pub fn check_documents_collecting_type_info(
    files: &[ParsedSourceFile],
    event_log: &mut EventLog,
    type_info_for: Option<&Path>,
) -> DocumentTypeInfo {
    check_documents_collecting_type_info_with_options(files, event_log, type_info_for, false)
}

pub fn check_documents_collecting_type_info_with_options(
    files: &[ParsedSourceFile],
    event_log: &mut EventLog,
    type_info_for: Option<&Path>,
    allow_missing_ids: bool,
) -> DocumentTypeInfo {
    let mut all = check_documents_collecting_type_infos(
        files,
        event_log,
        type_info_for,
        false,
        allow_missing_ids,
    );
    type_info_for
        .and_then(|target| all.keys().find(|path| is_same_file(target, path)).cloned())
        .and_then(|path| all.remove(&path))
        .unwrap_or_default()
}

/// Runs one semantic pass and records expression types for every source file.
/// The viewer uses this so type annotations do not require one check per page.
pub fn check_documents_collecting_all_type_info(
    files: &[ParsedSourceFile],
    event_log: &mut EventLog,
) -> CollectionTypeInfo {
    check_documents_collecting_all_type_info_with_options(files, event_log, false)
}

pub fn check_documents_collecting_all_type_info_with_options(
    files: &[ParsedSourceFile],
    event_log: &mut EventLog,
    allow_missing_ids: bool,
) -> CollectionTypeInfo {
    check_documents_collecting_type_infos(files, event_log, None, true, allow_missing_ids)
}

pub(super) fn collect_document_definitions(
    file: &ParsedSourceFile,
    registry: &mut SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut locator = SourceLocator::new(&file.source);
    for item in &file.document.items {
        if let Some(rule) = disambiguation_rule_from_item(item) {
            let position = None;
            if registry
                .disambiguations
                .iter()
                .any(|existing| existing.key == rule.key)
            {
                emit_error(
                    event_log,
                    &file.path,
                    position,
                    format!(
                        "Duplicate disambiguation for `{}`",
                        format_disambiguation_key(&rule.key)
                    ),
                );
            } else {
                registry.disambiguations.push(rule);
            }
            continue;
        }

        let Some(definition) = definition_item(item) else {
            continue;
        };
        let kind = definition.kind;
        let full_shape = shape_for_header(definition.heading);
        let position = locator.locate_heading(&full_shape);
        if matches!(definition.heading, CommandHeader::InfixSpec(spec) if spec.refinement.is_none())
            && kind != DefinitionKind::Declares
        {
            emit_error(
                event_log,
                &file.path,
                position,
                "Spec-infix headings may only be used with Declares entries",
            );
            continue;
        }
        if (matches!(definition.heading, CommandHeader::Refined(_))
            || matches!(definition.heading, CommandHeader::InfixSpec(spec) if spec.refinement.is_some()))
            && kind != DefinitionKind::Refines
        {
            emit_error(
                event_log,
                &file.path,
                position,
                "Refined command headings may only be used with Refines entries",
            );
            continue;
        }
        check_documented_rendering(file, kind, definition.documented, position, event_log);
        let placeholder_pattern = match placeholder_signature_for_header(definition.heading) {
            Ok(pattern) => pattern.map(|(_, pattern)| pattern),
            Err(message) => {
                emit_error(event_log, &file.path, position, message);
                continue;
            }
        };
        for header_shape in shapes_for_header(definition.heading) {
            if let Some(previous) = registry.definitions.get(&header_shape.shape.signature) {
                emit_error(
                    event_log,
                    &file.path,
                    position,
                    format!(
                        "Duplicate command signature `{}` in {}; previously defined as {} in {}",
                        header_shape.shape.signature,
                        kind.label(),
                        previous.kind.label(),
                        display_definition_location(previous)
                    ),
                );
                continue;
            }

            let type_shape = header_shape.clone();
            let registered_signature = header_shape.shape.signature.clone();
            registry.definitions.insert(
                registered_signature.clone(),
                DefinitionEntry {
                    kind,
                    shape: header_shape.shape,
                    path: file.path.clone(),
                    position,
                    placeholder_pattern: placeholder_pattern.clone(),
                },
            );
            if let Some(pattern) = &placeholder_pattern {
                registry
                    .placeholder_definitions
                    .entry(pattern.general_signature.clone())
                    .or_default()
                    .push(registered_signature);
            }
            collect_definition_type_metadata(item, &type_shape, registry);
        }
    }
}

pub(super) fn definition_item(item: &TopLevelItem) -> Option<DefinitionItem<'_>> {
    match item {
        TopLevelItem::Declares(group) => Some(DefinitionItem {
            kind: DefinitionKind::Declares,
            heading: &group.heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Defines(group) => Some(DefinitionItem {
            kind: DefinitionKind::Defines,
            heading: &group.heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Realizes(group) => Some(DefinitionItem {
            kind: DefinitionKind::Realizes,
            heading: &group.heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Refines(group) => Some(DefinitionItem {
            kind: DefinitionKind::Refines,
            heading: &group.heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::States(group) => Some(DefinitionItem {
            kind: DefinitionKind::States,
            heading: &group.heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Axiom(group) => group.heading.as_ref().map(|heading| DefinitionItem {
            kind: DefinitionKind::Axiom,
            heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Theorem(group) => group.heading.as_ref().map(|heading| DefinitionItem {
            kind: DefinitionKind::Theorem,
            heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Conjecture(group) => group.heading.as_ref().map(|heading| DefinitionItem {
            kind: DefinitionKind::Conjecture,
            heading,
            documented: group.documented.as_ref(),
        }),
        TopLevelItem::Example(group) => group.heading.as_ref().map(|heading| DefinitionItem {
            kind: DefinitionKind::Example,
            heading,
            documented: None,
        }),
        TopLevelItem::Equivalent(group) => Some(DefinitionItem {
            kind: DefinitionKind::Equivalent,
            heading: &group.heading,
            documented: group.documented.as_ref(),
        }),
        _ => None,
    }
}

pub(super) fn check_documented_rendering(
    file: &ParsedSourceFile,
    kind: DefinitionKind,
    documented: Option<&DocumentedSection>,
    position: Option<SourcePosition>,
    event_log: &mut EventLog,
) {
    if !matches!(
        kind,
        DefinitionKind::Declares
            | DefinitionKind::Defines
            | DefinitionKind::Realizes
            | DefinitionKind::Refines
            | DefinitionKind::States
    ) {
        return;
    }

    if kind == DefinitionKind::Refines {
        let has_adjective = documented.is_some_and(|section| {
            section
                .arguments
                .iter()
                .any(|item| matches!(item, DocumentedItem::Adjective(_)))
        });

        if !has_adjective {
            emit_error(
                event_log,
                &file.path,
                position,
                "Refines entries must include an `adjective:` item in `Documented:`",
            );
        }
        return;
    }

    let has_rendering = documented.is_some_and(|section| {
        section.arguments.iter().any(|item| match item {
            DocumentedItem::Written(_) => true,
            DocumentedItem::Called(_) => true,
            _ => false,
        })
    });

    if !has_rendering {
        emit_error(
            event_log,
            &file.path,
            position,
            format!(
                "{} entries must include either a `called:` or `written:` item in `Documented:`",
                kind.label()
            ),
        );
    }
}

// =============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
struct MappingFormParts {
    name: String,
    parameters: Vec<String>,
    magnetic: bool,
}

fn check_documents_collecting_type_infos(
    files: &[ParsedSourceFile],
    event_log: &mut EventLog,
    type_info_for: Option<&Path>,
    collect_all: bool,
    allow_missing_ids: bool,
) -> CollectionTypeInfo {
    validate_top_level_item_ids(files, event_log, allow_missing_ids);
    validate_top_level_writing_count(files, event_log);
    validate_documented_mapping_writing(files, event_log);
    validate_resource_references(files, event_log);

    let mut registry = SignatureRegistry::default();
    for file in files {
        collect_document_definitions(file, &mut registry, event_log);
    }
    collect_numeric_specifications(files, &mut registry, event_log);

    for file in files {
        validate_document_references(file, &registry, event_log);
    }

    let mut type_info = CollectionTypeInfo::new();
    for file in files {
        let recording =
            collect_all || type_info_for.is_some_and(|target| is_same_file(target, &file.path));
        if recording {
            *registry.recorder.borrow_mut() = Some(TypeRecorder::new(&file.source));
        }

        validate_document_types(file, &registry, event_log);

        if recording && let Some(recorder) = registry.recorder.borrow_mut().take() {
            type_info.insert(file.path.clone(), recorder.finish());
        }
    }
    type_info
}

/// Whether two paths name the same file, tolerating the difference between the
/// symlinked path an editor reports and the path the collection walked.
fn is_same_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Restricts documented `writing:` rules to mapping-shaped `Declares:` items and
/// requires their target to mirror that mapping exactly.
fn validate_documented_mapping_writing(files: &[ParsedSourceFile], event_log: &mut EventLog) {
    for file in files {
        for (index, item) in file.document.items.iter().enumerate() {
            let row = file
                .item_ids
                .get(index)
                .map(|id| id.group_row)
                .unwrap_or_default();
            let documented = documented_section(item);
            let Some(documented) = documented else {
                continue;
            };
            let writing = documented.arguments.iter().filter_map(|item| match item {
                DocumentedItem::Writing(group) => Some(group),
                _ => None,
            });

            match item {
                TopLevelItem::Declares(group) => {
                    let mapping = declares_mapping_parts(&group.declares.argument);
                    for writing in writing {
                        let Some(mapping) = &mapping else {
                            event_log.user_error_at_file_row(
                                Some(ORIGIN),
                                file.path.clone(),
                                row,
                                "Documented `writing:` is only allowed when `Declares:` targets a mapping",
                            );
                            continue;
                        };
                        if !mapping_writing_target_matches(&writing.writing.argument, mapping) {
                            event_log.user_error_at_file_row(
                                Some(ORIGIN),
                                file.path.clone(),
                                row,
                                format!(
                                    "Documented `writing:` must be exactly `{}` or `{}`",
                                    mapping_form_label(mapping, true),
                                    mapping_form_label(mapping, false),
                                ),
                            );
                        }
                    }
                }
                _ => {
                    for _ in writing {
                        event_log.user_error_at_file_row(
                            Some(ORIGIN),
                            file.path.clone(),
                            row,
                            "Documented `writing:` is only allowed inside a mapping-shaped `Declares:` item",
                        );
                    }
                }
            }
        }
    }
}

fn references_section(item: &TopLevelItem) -> Option<&ReferencesSection> {
    match item {
        TopLevelItem::Disambiguates(group) => group.references.as_ref(),
        TopLevelItem::Declares(group) => group.references.as_ref(),
        TopLevelItem::Defines(group) => group.references.as_ref(),
        TopLevelItem::Realizes(group) => group.references.as_ref(),
        TopLevelItem::Refines(group) => group.references.as_ref(),
        TopLevelItem::States(group) => group.references.as_ref(),
        TopLevelItem::Equivalent(group) => group.references.as_ref(),
        TopLevelItem::Axiom(group) => group.references.as_ref(),
        TopLevelItem::Theorem(group) => group.references.as_ref(),
        TopLevelItem::Example(group) => group.references.as_ref(),
        TopLevelItem::Conjecture(group) => group.references.as_ref(),
        TopLevelItem::Relation(group) => group.references.as_ref(),
        _ => None,
    }
}

fn validate_resource_references(files: &[ParsedSourceFile], event_log: &mut EventLog) {
    let mut defined_resources = HashSet::<String>::new();
    for file in files {
        for item in &file.document.items {
            if let TopLevelItem::Resource(group) = item {
                defined_resources.insert(group.heading.parts.join("."));
            }
        }
    }

    for file in files {
        let mut locator = SourceLocator::new(&file.source);
        for (index, item) in file.document.items.iter().enumerate() {
            locator.begin_item();
            let Some(references) = references_section(item) else {
                continue;
            };
            let fallback_row = file
                .item_ids
                .get(index)
                .map(|id| id.group_row)
                .unwrap_or_default();

            for ref_item in &references.arguments {
                match ref_item {
                    ReferenceItem::Resource(header) => {
                        check_resource_header_defined(
                            header,
                            &defined_resources,
                            file,
                            &mut locator,
                            fallback_row,
                            event_log,
                        );
                    }
                    ReferenceItem::ForEntry(for_group) => {
                        for header in &for_group.entry.arguments {
                            check_resource_header_defined(
                                header,
                                &defined_resources,
                                file,
                                &mut locator,
                                fallback_row,
                                event_log,
                            );
                        }
                    }
                }
            }
        }
    }
}

fn check_resource_header_defined(
    header: &ResourceHeader,
    defined_resources: &HashSet<String>,
    file: &ParsedSourceFile,
    locator: &mut SourceLocator<'_>,
    fallback_row: usize,
    event_log: &mut EventLog,
) {
    let key = header.parts.join(".");
    if defined_resources.contains(&key) {
        return;
    }
    let position = locator
        .locate_resource_reference(&key)
        .or(Some(SourcePosition {
            row: fallback_row,
            column: 0,
        }));
    emit_error(
        event_log,
        &file.path,
        position,
        format!("Undefined resource `${key}`"),
    );
}

fn documented_section(item: &TopLevelItem) -> Option<&DocumentedSection> {
    match item {
        TopLevelItem::Disambiguates(group) => group.documented.as_ref(),
        TopLevelItem::Declares(group) => group.documented.as_ref(),
        TopLevelItem::Defines(group) => group.documented.as_ref(),
        TopLevelItem::Realizes(group) => group.documented.as_ref(),
        TopLevelItem::Refines(group) => group.documented.as_ref(),
        TopLevelItem::States(group) => group.documented.as_ref(),
        TopLevelItem::Axiom(group) => group.documented.as_ref(),
        TopLevelItem::Theorem(group) => group.documented.as_ref(),
        TopLevelItem::Conjecture(group) => group.documented.as_ref(),
        TopLevelItem::Equivalent(group) => group.documented.as_ref(),
        TopLevelItem::Relation(group) => group.documented.as_ref(),
        TopLevelItem::Topic(group) => group.documented.as_ref(),
        _ => None,
    }
}

fn declares_mapping_parts(target: &DeclaresTarget) -> Option<MappingFormParts> {
    match target {
        DeclaresTarget::Form(form) => mapping_form_parts(form),
        // A target that names the type it extends splits `X ::= x(i_)` into the
        // subject `X` and the expansion `x(i_)`, so the mapping may live on
        // either side.
        DeclaresTarget::Declaration(statement) => single_subject_form(&statement.subject)
            .and_then(mapping_form_parts)
            .or_else(|| {
                statement
                    .expansion
                    .as_ref()
                    .and_then(single_subject_form)
                    .and_then(mapping_form_parts)
            }),
    }
}

/// The lone form of an `is` subject, when it has exactly one and it is not an
/// operator.
fn single_subject_form(subject: &IsSubject) -> Option<&FormOrDeclaration> {
    match &subject.kind {
        IsSubjectKind::Forms(forms) => match forms.as_slice() {
            [IsSubjectForm::Form(form)] => Some(form),
            _ => None,
        },
        IsSubjectKind::Operator(_) => None,
    }
}

fn mapping_form_parts(form: &FormOrDeclaration) -> Option<MappingFormParts> {
    let FormOrDeclarationKind::FunctionDeclaration { form, .. } = &form.kind else {
        return None;
    };
    Some(MappingFormParts {
        name: form.name.clone(),
        parameters: form
            .magnetic_placeholder
            .iter()
            .map(|placeholder| placeholder.name.clone())
            .chain(
                form.placeholders
                    .iter()
                    .map(|placeholder| placeholder.name.clone()),
            )
            .collect(),
        magnetic: form.magnetic_placeholder.is_some(),
    })
}

fn mapping_writing_target_matches(
    target: &MappingWritingTarget,
    expected: &MappingFormParts,
) -> bool {
    match target {
        MappingWritingTarget::Mapping(form) => {
            mapping_form_parts(form).is_some_and(|parts| parts == *expected)
        }
        MappingWritingTarget::Invocation(expression) => {
            let ExpressionKind::FunctionCall { name, arguments } = &expression.kind else {
                return false;
            };
            name == &expected.name
                && arguments.len() == expected.parameters.len()
                && arguments
                    .iter()
                    .zip(&expected.parameters)
                    .all(|(argument, parameter)| {
                        matches!(
                            &argument.kind,
                            ExpressionKind::Name(name)
                                if name == parameter
                                    && argument.span.end.saturating_sub(argument.span.start)
                                        == name.len()
                        )
                    })
        }
    }
}

fn mapping_form_label(mapping: &MappingFormParts, placeholders: bool) -> String {
    let arguments = mapping
        .parameters
        .iter()
        .map(|parameter| {
            if placeholders {
                let suffix = if mapping.magnetic { "__" } else { "_" };
                format!("{parameter}{suffix}")
            } else {
                parameter.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{}({arguments})", mapping.name)
}

fn validate_top_level_item_ids(
    files: &[ParsedSourceFile],
    event_log: &mut EventLog,
    allow_missing_ids: bool,
) {
    let mut seen: HashMap<String, (PathBuf, usize)> = HashMap::new();

    for file in files {
        for id in &file.item_ids {
            let row = id.id_row.unwrap_or(id.group_row);
            let Some(value) = id.value.as_ref() else {
                if id.id_row.is_none() && allow_missing_ids {
                    continue;
                }
                let message = if id.id_row.is_some() {
                    "`Id:` section must contain a quoted UUID"
                } else {
                    "Top-level item must include an `Id:` section (run `mlg id` to generate missing IDs)"
                };
                event_log.user_error_at_file_row(Some(ORIGIN), file.path.clone(), row, message);
                continue;
            };

            if !is_uuid(value) {
                event_log.user_error_at_file_row(
                    Some(ORIGIN),
                    file.path.clone(),
                    row,
                    format!("`Id:` value `{value}` must be a UUID"),
                );
                continue;
            }

            if let Some((first_path, first_row)) = seen.get(value) {
                event_log.user_error_at_file_row(
                    Some(ORIGIN),
                    file.path.clone(),
                    row,
                    format!(
                        "Duplicate Id `{value}`; first used at {}:{}",
                        first_path.display(),
                        first_row + 1
                    ),
                );
            } else {
                seen.insert(value.clone(), (file.path.clone(), row));
            }
        }
    }
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 36
        && bytes[8] == b'-'
        && bytes[13] == b'-'
        && bytes[18] == b'-'
        && bytes[23] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
}

fn validate_top_level_writing_count(files: &[ParsedSourceFile], event_log: &mut EventLog) {
    let mut first: Option<(PathBuf, usize)> = None;

    for file in files {
        for (index, item) in file.document.items.iter().enumerate() {
            if !matches!(item, TopLevelItem::Writing(_)) {
                continue;
            }

            let row = file
                .item_ids
                .get(index)
                .map(|id| id.group_row)
                .unwrap_or_default();
            if let Some((first_path, first_row)) = &first {
                event_log.user_error_at_file_row(
                    Some(ORIGIN),
                    file.path.clone(),
                    row,
                    format!(
                        "Only one top-level `Writing:` item is allowed per collection; first used at {}:{}",
                        first_path.display(),
                        first_row + 1
                    ),
                );
            } else {
                first = Some((file.path.clone(), row));
            }
        }
    }
}

fn format_disambiguation_key(key: &DisambiguationKey) -> String {
    match key {
        DisambiguationKey::BinaryOperator(operator)
        | DisambiguationKey::PrefixOperator(operator)
        | DisambiguationKey::PostfixOperator(operator) => operator.clone(),
        DisambiguationKey::Function { name, arity } => format!("{name}/{arity}"),
    }
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed_file(path: &str, source: &str) -> ParsedSourceFile {
        let mut event_log = EventLog::new();
        let document = parse_document(source, &mut event_log);
        assert!(!event_log.has_errors(), "{:#?}", event_log.events());

        ParsedSourceFile {
            path: PathBuf::from(path),
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
        }
    }

    #[test]
    fn reports_more_than_one_top_level_writing_group() {
        let files = vec![
            parsed_file(
                "a.mlg",
                r#"Writing:
. "alpha :~> \alpha"
Id: "11111111-1111-4111-8111-111111111111"
"#,
            ),
            parsed_file(
                "b.mlg",
                r#"Writing:
. "beta :~> \beta"
Id: "22222222-2222-4222-8222-222222222222"
"#,
            ),
        ];

        let mut event_log = EventLog::new();
        check_documents(&files, &mut event_log);

        assert!(
            event_log
                .events()
                .iter()
                .any(|event| event.as_message().is_some_and(|message| message
                    .message
                    .contains("Only one top-level `Writing:` item")))
        );
    }

    #[test]
    fn accepts_mapping_writing_for_exact_definition_and_invocation_forms() {
        let files = vec![parsed_file(
            "mapping.mlg",
            r#"[\real.sequence]
Declares: X ::= x(i_)
Appendix:
. called: "real sequence"
. writing: x(i)
  as: "x?_{i?}"
. writing: x(i_)
  as: "\left\{x?\right\}_{i_?=1}^{\infty}"
Id: "11111111-1111-4111-8111-111111111111"
"#,
        )];
        let mut event_log = EventLog::new();

        validate_documented_mapping_writing(&files, &mut event_log);

        assert!(!event_log.has_errors(), "{:#?}", event_log.events());
    }

    #[test]
    fn rejects_mapping_writing_outside_matching_mapping_declares() {
        let files = vec![
            parsed_file(
                "not-mapping.mlg",
                r#"[\thing]
Declares: X
Appendix:
. called: "thing"
. writing: x(i)
  as: "x?_{i?}"
Id: "11111111-1111-4111-8111-111111111111"
"#,
            ),
            parsed_file(
                "wrong-form.mlg",
                r#"[\real.sequence]
Declares: x(i_)
Appendix:
. called: "real sequence"
. writing: x(j)
  as: "x?_{j?}"
Id: "22222222-2222-4222-8222-222222222222"
"#,
            ),
            parsed_file(
                "defines.mlg",
                r#"[\sequence]
Defines: X is \type
Appendix:
. called: "sequence"
. writing: x(i)
  as: "x?_{i?}"
Id: "33333333-3333-4333-8333-333333333333"
"#,
            ),
            parsed_file(
                "wrong-placeholder-kind.mlg",
                r#"[\ordinary.mapping]
Declares: x(i_)
Appendix:
. called: "ordinary mapping"
. writing: x(i__)
  as: "x?_{i_?}"
Id: "44444444-4444-4444-8444-444444444444"
"#,
            ),
            parsed_file(
                "partly-replaced-placeholders.mlg",
                r#"[\binary.mapping]
Declares: x(i_, j_)
Appendix:
. called: "binary mapping"
. writing: x(i_, j)
  as: "x?_{i_?,j?}"
Id: "55555555-5555-4555-8555-555555555555"
"#,
            ),
        ];
        let mut event_log = EventLog::new();

        validate_documented_mapping_writing(&files, &mut event_log);

        let messages = event_log
            .events()
            .iter()
            .filter_map(|event| event.as_message())
            .map(|message| message.message.as_str())
            .collect::<Vec<_>>();
        assert_eq!(messages.len(), 5);
        assert!(messages[0].contains("only allowed when `Declares:` targets a mapping"));
        assert!(messages[1].contains("must be exactly `x(i_)` or `x(i)`"));
        assert!(messages[2].contains("only allowed inside a mapping-shaped `Declares:`"));
        assert!(messages[3].contains("must be exactly `x(i_)` or `x(i)`"));
        assert!(messages[4].contains("must be exactly `x(i_, j_)` or `x(i, j)`"));
    }

    #[test]
    fn theorem_prose_inherits_given_symbols_and_later_aliases_but_not_conclusion_bindings() {
        let valid = parsed_file(
            "valid-proof.mlg",
            r#"Theorem:
given: x is \\expression
then:
. exists: y is \\expression
  suchThat: y = y
Proof:
. "Suppose {.reflect(x) = x.}."
Appendix:
. aliases:
  . alias: reflect(x_) :=> x_
Id: "11111111-1111-4111-8111-111111111111"
"#,
        );
        let mut valid_log = EventLog::new();
        check_documents(&[valid], &mut valid_log);
        assert!(!valid_log.has_errors(), "{:#?}", valid_log.events());

        let invalid = parsed_file(
            "invalid-proof.mlg",
            r#"Theorem:
given: x is \\expression
then:
. exists: y is \\expression
  suchThat: y = y
Proof:
. "Suppose {.y = x.}."
Id: "22222222-2222-4222-8222-222222222222"
"#,
        );
        let mut invalid_log = EventLog::new();
        check_documents(&[invalid], &mut invalid_log);
        assert!(
            invalid_log.events().iter().any(|event| event
                .as_message()
                .is_some_and(|message| message.message.contains("Unrecognized symbol `y`"))),
            "{:#?}",
            invalid_log.events()
        );

        let invalid_alias = parsed_file(
            "invalid-proof-alias.mlg",
            r#"Theorem:
given: x is \\expression
then: x = x
Proof:
. "Suppose {.reflect(x) = x.}."
Appendix:
. aliases:
  . alias: reflect(x_) :=> missing
Id: "33333333-3333-4333-8333-333333333333"
"#,
        );
        let mut invalid_alias_log = EventLog::new();
        check_documents(&[invalid_alias], &mut invalid_alias_log);
        assert!(
            invalid_alias_log.events().iter().any(|event| event
                .as_message()
                .is_some_and(|message| message.message.contains("Unrecognized symbol `missing`"))),
            "{:#?}",
            invalid_alias_log.events()
        );
    }

    #[test]
    fn validates_resource_references_against_defined_resources() {
        let bib = parsed_file(
            "bibliography.mlg",
            r#"[$ahlfors.1979]
Resource:
. title: "Complex Analysis"
. author: "Lars V. Ahlfors"
Id: "11111111-1111-4111-8111-111111111111"
"#,
        );
        let valid_usage = parsed_file(
            "valid.mlg",
            r#"Theorem:
given: x is \\expression
then: (x = x)[:1:]
Appendix:
. references:
  . $ahlfors.1979:page{17}
  . for: (:1:)
    entry: $ahlfors.1979
Id: "22222222-2222-4222-8222-222222222222"
"#,
        );
        let mut valid_log = EventLog::new();
        check_documents(&[bib.clone(), valid_usage], &mut valid_log);
        assert!(!valid_log.has_errors(), "{:#?}", valid_log.events());

        let invalid_usage = parsed_file(
            "invalid.mlg",
            r#"Theorem:
given: x is \\expression
then: (x = x)[:1:]
Appendix:
. references:
  . $missing.book:page{5}
  . for: (:1:)
    entry: $missing.entry
Id: "33333333-3333-4333-8333-333333333333"
"#,
        );
        let mut invalid_log = EventLog::new();
        check_documents(&[bib, invalid_usage], &mut invalid_log);
        let messages: Vec<&str> = invalid_log
            .events()
            .iter()
            .filter_map(|event| event.as_message())
            .map(|message| message.message.as_str())
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("Undefined resource `$missing.book`")),
            "expected undefined `$missing.book` diagnostic, got {messages:#?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("Undefined resource `$missing.entry`")),
            "expected undefined `$missing.entry` diagnostic, got {messages:#?}"
        );
    }
}
