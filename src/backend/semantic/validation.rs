use super::*;
use std::collections::{HashSet, VecDeque};

pub(super) fn validate_document_references(
    file: &ParsedSourceFile,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let mut locator = SourceLocator::new(&file.source);
    for item in &file.document.items {
        locator.begin_item();
        let local_aliases = collect_local_command_alias_shapes(top_level_item_aliases(item));
        walk_top_level_item_body(item, &mut |shape| {
            validate_reference_shape_with_local_aliases(
                file.path.as_path(),
                locator.locate_reference(shape),
                shape,
                &local_aliases,
                None,
                registry,
                event_log,
            );
        });
        if let Some(aliases) = top_level_item_aliases(item) {
            for alias_item in &aliases.arguments {
                let AliasItem::Alias(group) = alias_item;
                let own_signature = local_alias_command_signature(&group.alias.argument);
                walk_local_alias_rhs(&group.alias.argument, &mut |shape| {
                    validate_reference_shape_with_local_aliases(
                        file.path.as_path(),
                        locator.locate_reference(shape),
                        shape,
                        &local_aliases,
                        own_signature.as_deref(),
                        registry,
                        event_log,
                    );
                });
            }
        }
    }
}

fn collect_local_command_alias_shapes(
    aliases: Option<&AliasesSection>,
) -> HashMap<String, SignatureShape> {
    let mut shapes = HashMap::new();
    let Some(aliases) = aliases else {
        return shapes;
    };
    for alias_item in &aliases.arguments {
        let AliasItem::Alias(group) = alias_item;
        let AliasKind::Expression(alias) = &group.alias.argument else {
            continue;
        };
        let shape = match &alias.lhs {
            ExpressionAliasLhs::Command(command) => shape_for_command_header_node(command),
            ExpressionAliasLhs::InfixCommand(command) => shape_for_infix_command_header(command),
            ExpressionAliasLhs::Form(_) | ExpressionAliasLhs::Member(_) => continue,
        };
        shapes.entry(shape.signature.clone()).or_insert(shape);
    }
    shapes
}

fn local_alias_command_signature(kind: &AliasKind) -> Option<String> {
    let AliasKind::Expression(alias) = kind else {
        return None;
    };
    match &alias.lhs {
        ExpressionAliasLhs::Command(command) => Some(shape_for_command_header_node(command).signature),
        ExpressionAliasLhs::InfixCommand(command) => {
            Some(shape_for_infix_command_header(command).signature)
        }
        ExpressionAliasLhs::Form(_) | ExpressionAliasLhs::Member(_) => None,
    }
}

fn validate_reference_shape_with_local_aliases(
    path: &Path,
    position: Option<SourcePosition>,
    shape: &SignatureShape,
    local_aliases: &HashMap<String, SignatureShape>,
    exclude_signature: Option<&str>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if exclude_signature != Some(shape.signature.as_str())
        && let Some(local_shape) = local_aliases.get(&shape.signature)
    {
        if !argument_groups_match(&local_shape.arg_groups, &shape.arg_groups) {
            emit_error(
                event_log,
                path,
                position,
                format!(
                    "Command signature `{}` expects argument shape `{}` but found `{}`",
                    shape.signature,
                    format_arg_groups(&local_shape.arg_groups),
                    format_arg_groups(&shape.arg_groups)
                ),
            );
        }
        return;
    }

    validate_reference_shape(path, position, shape, registry, event_log);
}

pub(super) fn validate_reference_shape(
    path: &Path,
    position: Option<SourcePosition>,
    shape: &SignatureShape,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    if !registry.definitions.contains_key(&shape.signature)
        && shape.signature.contains("::")
        && !shape.fallback_shapes.is_empty()
    {
        validate_refined_reference_shape(path, position, shape, registry, event_log);
        return;
    }

    let resolved = match resolve_definition_signature(shape, registry) {
        Ok(resolved) => resolved,
        Err(message) => {
            emit_error(event_log, path, position, message);
            return;
        }
    };
    let Some(signature) = resolved else {
        emit_error(
            event_log,
            path,
            position,
            format!("Undefined command signature `{}`", shape.signature),
        );
        return;
    };
    let definition = registry
        .definitions
        .get(signature)
        .expect("resolved definition signature exists");

    if !argument_groups_match(&definition.shape.arg_groups, &shape.arg_groups) {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Command signature `{}` expects argument shape `{}` but found `{}`",
                shape.signature,
                format_arg_groups(&definition.shape.arg_groups),
                format_arg_groups(&shape.arg_groups)
            ),
        );
    }
}

/// Validates a refined command reference (such as `\(nonempty)::set.of.sets` or
/// `\(continuous, bounded)::function:on{A}:to{B}` or `A \:(nonempty)::subset:/ B`)
/// when the exact combined signature is not directly registered.
///
/// The base signature must exist and match its argument groups, and each
/// refinement part must resolve to a `Refines:` definition either on the base
/// signature itself or on a direct/transitive supertype of the base signature.
fn validate_refined_reference_shape(
    path: &Path,
    position: Option<SourcePosition>,
    shape: &SignatureShape,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let base_shape = &shape.fallback_shapes[0];
    let Some(base_def) = registry.definitions.get(&base_shape.signature) else {
        emit_error(
            event_log,
            path,
            position,
            format!("Undefined command signature `{}`", shape.signature),
        );
        return;
    };
    if !argument_groups_match(&base_def.shape.arg_groups, &base_shape.arg_groups) {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Command signature `{}` expects argument shape `{}` but found `{}`",
                base_shape.signature,
                format_arg_groups(&base_def.shape.arg_groups),
                format_arg_groups(&base_shape.arg_groups)
            ),
        );
        return;
    }

    let part_shapes: &[SignatureShape] = if shape.fallback_shapes.len() > 1 {
        &shape.fallback_shapes[1..]
    } else {
        std::slice::from_ref(shape)
    };

    for part_shape in part_shapes {
        if let Some(part_def) = registry.definitions.get(&part_shape.signature) {
            if !argument_groups_match(&part_def.shape.arg_groups, &part_shape.arg_groups) {
                emit_error(
                    event_log,
                    path,
                    position,
                    format!(
                        "Command signature `{}` expects argument shape `{}` but found `{}`",
                        part_shape.signature,
                        format_arg_groups(&part_def.shape.arg_groups),
                        format_arg_groups(&part_shape.arg_groups)
                    ),
                );
            }
            continue;
        }

        let Some(refinement_prefix) = refined_signature_prefix(&part_shape.signature) else {
            emit_error(
                event_log,
                path,
                position,
                format!("Undefined command signature `{}`", part_shape.signature),
            );
            continue;
        };
        let Some((anc_sig, anc_def)) =
            resolve_inherited_refinement_definition(&base_shape.signature, &refinement_prefix, registry)
        else {
            emit_error(
                event_log,
                path,
                position,
                format!("Undefined command signature `{}`", part_shape.signature),
            );
            continue;
        };

        let part_own_arg_count = part_shape
            .arg_groups
            .len()
            .saturating_sub(base_shape.arg_groups.len());
        let part_own_arg_groups = &part_shape.arg_groups[..part_own_arg_count];
        let anc_base_arg_count = registry
            .definitions
            .get(&anc_sig)
            .map(|def| def.shape.arg_groups.len())
            .unwrap_or(0);
        let expected_part_args = &anc_def.shape.arg_groups[..anc_def
            .shape
            .arg_groups
            .len()
            .saturating_sub(anc_base_arg_count)];
        if !argument_groups_match(expected_part_args, part_own_arg_groups) {
            emit_error(
                event_log,
                path,
                position,
                format!(
                    "Command signature `{}` expects argument shape `{}` but found `{}`",
                    part_shape.signature,
                    format_arg_groups(expected_part_args),
                    format_arg_groups(part_own_arg_groups)
                ),
            );
        }
    }
}

/// Extracts the refinement prefix before the final `::` of a refined signature
/// (supporting both ordinary `\a::b` and spec-infix `\:a::b:/`).
pub(super) fn refined_signature_prefix(signature: &str) -> Option<String> {
    let body = if let Some(inner) = signature.strip_prefix("\\:").and_then(|s| s.strip_suffix(":/")) {
        inner
    } else {
        signature.strip_prefix('\\')?
    };
    let (prefix, _) = body.rsplit_once("::")?;
    (!prefix.is_empty()).then(|| prefix.to_owned())
}

/// Walks direct and transitive supertypes of `base_signature` via
/// `registry.extension_rules` in breadth-first order. Also includes the bare
/// head of a tailed signature (e.g. `\function` for `\function:on:to`) so a
/// refinement defined on the bare base type still applies.
pub(super) fn ancestor_type_signatures(
    base_signature: &str,
    registry: &SignatureRegistry,
) -> Vec<String> {
    let mut visited = HashSet::new();
    visited.insert(base_signature.to_owned());
    let mut queue = VecDeque::new();
    queue.push_back(base_signature.to_owned());
    let mut ancestors = Vec::new();

    while let Some(current) = queue.pop_front() {
        // Bare head of a tailed command (e.g. `\function:on:to` -> `\function`).
        if !current.starts_with("\\:")
            && let Some((head, _)) = current.split_once(':')
            && visited.insert(head.to_owned())
        {
            ancestors.push(head.to_owned());
            queue.push_back(head.to_owned());
        }

        for rule in &registry.extension_rules {
            if rule.subtype_signature != current {
                continue;
            }
            let parent = match &rule.target {
                TypeFact::Is { signature, .. } => Some(signature.as_str()),
                TypeFact::RefinedIs { base_signature, .. } => Some(base_signature.as_str()),
                TypeFact::InfixSpec { signature, .. } => Some(signature.as_str()),
                _ => None,
            };
            if let Some(parent) = parent
                && visited.insert(parent.to_owned())
            {
                ancestors.push(parent.to_owned());
                queue.push_back(parent.to_owned());
            }
        }
    }

    ancestors
}

/// Resolves a refinement prefix (e.g. `nonempty` or `bounded:by`) against
/// `base_signature`'s ancestor supertypes, returning the matched ancestor base
/// signature and its `Refines:` definition entry.
pub(super) fn resolve_inherited_refinement_definition<'a>(
    base_signature: &str,
    refinement_prefix: &str,
    registry: &'a SignatureRegistry,
) -> Option<(String, &'a DefinitionEntry)> {
    for anc_sig in ancestor_type_signatures(base_signature, registry) {
        let candidate = if let Some(inner) =
            anc_sig.strip_prefix("\\:").and_then(|s| s.strip_suffix(":/"))
        {
            format!("\\:{refinement_prefix}::{inner}:/")
        } else if let Some(inner) = anc_sig.strip_prefix('\\') {
            format!("\\{refinement_prefix}::{inner}")
        } else {
            continue;
        };
        if let Some(entry) = registry.definitions.get(&candidate)
            && entry.kind == DefinitionKind::Refines
        {
            return Some((anc_sig, entry));
        }
    }
    None
}

pub(super) fn resolve_definition_signature<'a>(
    shape: &SignatureShape,
    registry: &'a SignatureRegistry,
) -> Result<Option<&'a str>, String> {
    if let Some((signature, _)) = registry.definitions.get_key_value(&shape.signature) {
        return Ok(Some(signature.as_str()));
    }
    let Some(invocation) = parse_placeholder_invocation_signature(shape) else {
        return Ok(shape
            .fallback_shapes
            .iter()
            .find_map(|fallback| registry.definitions.get_key_value(&fallback.signature))
            .map(|(signature, _)| signature.as_str()));
    };
    let Some(candidates) = registry
        .placeholder_definitions
        .get(&invocation.general_signature)
    else {
        return Ok(registry
            .definitions
            .get_key_value(&invocation.general_signature)
            .map(|(signature, _)| signature.as_str()));
    };

    let mut matches = candidates
        .iter()
        .filter_map(|signature| {
            let entry = registry.definitions.get(signature)?;
            let pattern = entry.placeholder_pattern.as_ref()?;
            placeholder_pattern_rank(pattern, &invocation).map(|rank| (rank, signature.as_str()))
        })
        .collect::<Vec<_>>();
    matches.sort_by(|left, right| right.0.cmp(&left.0));
    let Some((best_rank, best_signature)) = matches.first().copied() else {
        return Ok(None);
    };
    if matches.iter().skip(1).any(|(rank, _)| *rank == best_rank) {
        return Err(format!(
            "Invocation `{}` could not be resolved unambiguously among mapping-parameter signatures for `{}`",
            shape.signature, invocation.general_signature
        ));
    }
    Ok(Some(best_signature))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum BoundVariadicLength {
    Exact(usize),
    Symbolic(String),
}

pub(super) fn argument_groups_match(expected: &[ArgGroupShape], actual: &[ArgGroupShape]) -> bool {
    if actual.len() > expected.len() {
        return false;
    }

    let mut lengths = HashMap::<String, BoundVariadicLength>::new();
    for (expected, actual) in expected.iter().zip(actual) {
        if expected.delimiter != actual.delimiter {
            return false;
        }
        match &actual.count {
            ArgCount::Exact(actual_count) => match &expected.count {
                ArgCount::Exact(expected_count) if *expected_count != *actual_count => {
                    return false;
                }
                ArgCount::Exact(_) => {}
                ArgCount::Exact2D { .. }
                | ArgCount::Variadic2D { .. }
                | ArgCount::VariadicCall { .. }
                | ArgCount::VariadicCall2D => return false,
                ArgCount::Variadic { fixed, .. } if *actual_count < *fixed + 1 => return false,
                ArgCount::Variadic {
                    fixed,
                    length: Some(length),
                } => {
                    let bound = BoundVariadicLength::Exact(*actual_count - *fixed);
                    match lengths.insert(length.clone(), bound.clone()) {
                        Some(previous) if previous != bound => return false,
                        _ => {}
                    }
                }
                ArgCount::Variadic { length: None, .. } => {}
            },
            ArgCount::VariadicCall {
                leading_fixed,
                total_expressions,
                symbolic_length,
            } => match &expected.count {
                ArgCount::Variadic { fixed, length } => {
                    if *leading_fixed < *fixed {
                        return false;
                    }
                    if let (Some(len_name), Some(sym)) = (length, symbolic_length)
                        && *leading_fixed == *fixed
                        && *total_expressions == *fixed + 1
                    {
                        let bound = BoundVariadicLength::Symbolic(sym.clone());
                        match lengths.insert(len_name.clone(), bound.clone()) {
                            Some(previous) if previous != bound => return false,
                            _ => {}
                        }
                    }
                }
                _ => return false,
            },
            ArgCount::VariadicCall2D => {
                if !matches!(expected.count, ArgCount::Variadic2D { .. }) {
                    return false;
                }
            }
            ArgCount::Variadic { .. } | ArgCount::Variadic2D { .. } => {
                if expected.count != actual.count {
                    return false;
                }
            }
            ArgCount::Exact2D { row_lengths } => {
                let Some(columns) = row_lengths.first().copied() else {
                    return false;
                };
                if columns == 0 || row_lengths.iter().any(|count| *count != columns) {
                    return false;
                }
                match &expected.count {
                    ArgCount::Variadic2D {
                        row_length,
                        column_length,
                    } => {
                        let rows = row_lengths.len();
                        for (name, value) in [(row_length, rows), (column_length, columns)] {
                            if let Some(name) = name {
                                let bound = BoundVariadicLength::Exact(value);
                                match lengths.insert(name.clone(), bound.clone()) {
                                    Some(previous) if previous != bound => return false,
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => return false,
                }
            }
        }
    }

    expected[actual.len()..]
        .iter()
        .all(|group| group.delimiter == ArgDelimiter::Paren)
}

// =============================================================================

fn placeholder_pattern_rank(
    pattern: &PlaceholderSignaturePattern,
    invocation: &PlaceholderInvocation,
) -> Option<(u8, u8)> {
    let arity_rank = match pattern.mapping_arity {
        MappingArity::Exact(count) if count == invocation.mapping_arity => 2,
        MappingArity::Exact(_) => return None,
        MappingArity::Variadic => 1,
    };
    let selector_rank = if pattern.selectors.len() == 1
        && pattern.selectors[0] == MappingSelectorPattern::Variadic
    {
        1
    } else {
        if pattern.selectors.len() != invocation.selected_positions.len() {
            return None;
        }
        let mut rank = 3;
        for (expected, actual) in pattern.selectors.iter().zip(&invocation.selected_positions) {
            match expected {
                MappingSelectorPattern::Exact(position) if position == actual => {}
                MappingSelectorPattern::Exact(_) => return None,
                MappingSelectorPattern::Arbitrary => rank = rank.min(2),
                MappingSelectorPattern::Variadic => return None,
            }
        }
        rank
    };
    Some((arity_rank, selector_rank))
}

fn parse_placeholder_invocation_signature(shape: &SignatureShape) -> Option<PlaceholderInvocation> {
    let mapping_start = shape.signature.find("{_(")? + 3;
    let mapping_end = shape.signature[mapping_start..].find(")}")? + mapping_start;
    let mapping_arity = shape.signature[mapping_start..mapping_end]
        .parse::<usize>()
        .ok()?;
    let selected_positions = shape
        .signature
        .match_indices('#')
        .map(|(index, _)| {
            let digits = shape.signature[index + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>();
            digits.parse::<usize>().ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let general_signature = shape.fallback_shapes.first()?.signature.clone();
    Some(PlaceholderInvocation {
        signature: shape.signature.clone(),
        general_signature,
        mapping_arity,
        selected_positions,
    })
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(headers: &[&str]) -> SignatureRegistry {
        let mut registry = SignatureRegistry::default();
        for source in headers {
            let header = crate::frontend::formulation::parse_command_header(source)
                .expect("valid placeholder header");
            let (signature, pattern) = placeholder_signature_for_header(&header)
                .expect("valid placeholder rules")
                .expect("specialized placeholder signature");
            let shape = shape_for_header(&header);
            assert_eq!(shape.signature, signature);
            registry
                .placeholder_definitions
                .entry(pattern.general_signature.clone())
                .or_default()
                .push(signature.clone());
            registry.definitions.insert(
                signature,
                DefinitionEntry {
                    kind: DefinitionKind::Theorem,
                    shape,
                    path: PathBuf::from("test.mlg"),
                    position: None,
                    placeholder_pattern: Some(pattern),
                },
            );
        }
        registry
    }

    fn expression_shape(source: &str) -> SignatureShape {
        let expression = crate::frontend::formulation::parse_expression(source)
            .expect("valid placeholder invocation");
        let ExpressionKind::Command(command) = expression.kind else {
            panic!("expected command expression");
        };
        shape_for_command_expression(&command)
    }

    #[test]
    fn computes_mapping_parameter_signatures() {
        let cases = [
            (r"\integral{f(x_, y_)}:d{f.x_}", r"\integral{_(2)}:d{#1}"),
            (r"\integral{f(x_, y_)}:d{f.y_}", r"\integral{_(2)}:d{#2}"),
            (
                r"\integral{f(x_, y_)}:d{f.u?_, f.v?_}",
                r"\integral{_(2)}:d{#?, #?}",
            ),
            (
                r"\integral{f(x_[i_:=1...n])}:d{f.x1?_, f.x2?_}",
                r"\integral{_(*)}:d{#?, #?}",
            ),
            (
                r"\integral{f(x_[i_:=1...n])}:d{f.x_[i_[j_:=1...m]]}",
                r"\integral{_(*)}:d{#*}",
            ),
        ];
        for (source, expected) in cases {
            let header = crate::frontend::formulation::parse_command_header(source)
                .unwrap_or_else(|error| panic!("valid header `{source}`: {error}"));
            let (signature, pattern) = placeholder_signature_for_header(&header)
                .expect("valid placeholder rules")
                .expect("placeholder signature");
            assert_eq!(signature, expected);
            assert_eq!(pattern.general_signature, r"\integral:d");
        }
    }

    #[test]
    fn resolves_exact_arbitrary_and_variadic_mapping_parameter_overloads() {
        let registry = registry(&[
            r"\integral{f(x_, y_)}:d{f.x_}",
            r"\integral{f(x_, y_)}:d{f.y_}",
            r"\integral{f(x_[i_:=1...n])}:d{f.x1?_, f.x2?_}",
            r"\integral{f(x_[i_:=1...n])}:d{f.x_[i_[j_:=1...m]]}",
        ]);
        let first = expression_shape(r"\integral[x_, y_ is \real]{x_^2+y_^2}:d{x_}");
        let second = expression_shape(r"\integral[x_, y_ is \real]{x_^2+y_^2}:d{y_}");
        let pair = expression_shape(r"\integral[x_, y_, z_ is \real]{x_^2+y_^2+z_^2}:d{x_, y_}");
        let all = expression_shape(r"\integral[x_, y_, z_ is \real]{x_^2+y_^2+z_^2}:d{x_, y_, z_}");
        assert_eq!(
            resolve_definition_signature(&first, &registry).unwrap(),
            Some(r"\integral{_(2)}:d{#1}")
        );
        assert_eq!(
            resolve_definition_signature(&second, &registry).unwrap(),
            Some(r"\integral{_(2)}:d{#2}")
        );
        assert_eq!(
            resolve_definition_signature(&pair, &registry).unwrap(),
            Some(r"\integral{_(*)}:d{#?, #?}")
        );
        assert_eq!(
            resolve_definition_signature(&all, &registry).unwrap(),
            Some(r"\integral{_(*)}:d{#*}")
        );
    }

    #[test]
    fn rejects_invalid_mapping_parameter_header_layouts() {
        let cases = [
            (
                r"\baz{f(x_, y_)}:foo{f.x_}:bar{f.y_}",
                "exactly one curly argument group",
            ),
            (
                r"\baz{f(x_, y_)}:foo{f.x_, y}",
                "may contain only placeholders",
            ),
            (
                r"\baz{f}:foo{f.x_}",
                "require exactly one other curly argument group",
            ),
            (r"\baz{f(x_, y_)}:foo{f.z_}", "is not a parameter"),
            (
                r"\baz{f(x_, y_)}:foo{f.x?_}",
                "uses the name of an existing mapping parameter",
            ),
        ];
        for (source, expected) in cases {
            let header = crate::frontend::formulation::parse_command_header(source)
                .unwrap_or_else(|error| panic!("valid syntax `{source}`: {error}"));
            let error = placeholder_signature_for_header(&header)
                .expect_err("invalid mapping-parameter header");
            assert!(
                error.contains(expected),
                "expected `{error}` to contain `{expected}`"
            );
        }
    }
}
