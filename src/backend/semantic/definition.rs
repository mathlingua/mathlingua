use super::check::collect_document_definitions;
use super::*;

/// The resolved location of the top-level item that defines a command — the
/// position of the `\`-signature inside the item's `[...]` heading. Rows and
/// columns are zero-based.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionSite {
    pub path: PathBuf,
    pub row: usize,
    pub column: usize,
}

/// Resolve the command occurrence at byte `offset` within `target_source` to
/// the top-level item (`Declares`, `Defines`, `States`, ...) whose `[...]`
/// heading declares that command's signature.
///
/// `files` must supply every parsed document whose headings should be
/// searched, including the target itself so that a command defined and used in
/// the same file resolves. Returns `None` when the cursor is not inside a
/// command occurrence with a known definition.
pub fn find_definition(
    files: &[ParsedSourceFile],
    target_source: &str,
    offset: usize,
) -> Option<DefinitionSite> {
    let mut registry = SignatureRegistry::default();
    let mut sink = EventLog::new();
    for file in files {
        collect_document_definitions(file, &mut registry, &mut sink);
    }

    // Search a copy with ` ```mlg ` fenced examples blanked so a command that
    // only appears inside an illustrative example (embedded in a `Text:` value)
    // is never treated as a real occurrence. Commands named in ordinary
    // `called:`/`written:` prose stay visible. Offsets stay aligned with
    // `target_source`.
    let masked = mask_mlg_fences(target_source);
    let target_path = files
        .iter()
        .find(|file| file.source == target_source)
        .map(|file| file.path.clone())
        .unwrap_or_default();
    let local_defs = active_local_alias_definitions(target_source, offset);
    let signature = signature_at_offset(&masked, offset, &registry, &local_defs)
        .or_else(|| inherited_refined_signature_at_offset(&masked, offset, &registry))?;
    if let Some(local) = local_defs.iter().find(|def| def.signature == signature) {
        return Some(DefinitionSite {
            path: target_path,
            row: local.row,
            column: local.column,
        });
    }
    let entry = registry.definitions.get(&signature)?;
    let position = entry.position?;
    Some(DefinitionSite {
        path: entry.path.clone(),
        row: position.row,
        column: position.column,
    })
}

// =============================================================================

struct LocalAliasDefinition {
    signature: String,
    row: usize,
    column: usize,
}

/// Collects command and infix-command aliases defined in the `Appendix: . aliases:`
/// section of the top-level item covering `offset`. An alias entry whose own RHS
/// (after `:=>`) contains `offset` is excluded so that go-to-definition on a
/// self-overriding RHS resolves to the outer/global definition.
fn active_local_alias_definitions(source: &str, offset: usize) -> Vec<LocalAliasDefinition> {
    let mut line_starts = vec![0usize];
    for (idx, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            line_starts.push(idx + 1);
        }
    }
    let clamped = offset.min(source.len());
    let offset_row = match line_starts.binary_search(&clamped) {
        Ok(row) => row,
        Err(next) => next.saturating_sub(1),
    };

    let mut sink = EventLog::new();
    let groups = ProtoParser::new(source, &mut sink).parse();
    let Some(group) = groups
        .iter()
        .rev()
        .find(|group| group.metadata.row <= offset_row)
    else {
        return Vec::new();
    };

    let Some(appendix) = group
        .sections
        .iter()
        .find(|section| section.label == "Appendix")
    else {
        return Vec::new();
    };
    let Some(aliases_section) = appendix.arguments.iter().find_map(|arg| match arg {
        ProtoArgument::Group(sub) => sub.sections.iter().find(|sec| sec.label == "aliases"),
        _ => None,
    }) else {
        return Vec::new();
    };

    let mut defs = Vec::new();
    for arg in &aliases_section.arguments {
        let ProtoArgument::Group(alias_group) = arg else {
            continue;
        };
        let Some(alias_sec) = alias_group
            .sections
            .iter()
            .find(|sec| sec.label == "alias")
        else {
            continue;
        };
        let Some((raw_text, alias_row)) = alias_sec
            .inline_argument
            .as_deref()
            .map(|text| (text, alias_sec.metadata.row))
            .or_else(|| {
                alias_sec.arguments.iter().find_map(|inner| match inner {
                    ProtoArgument::Formulation(f) => Some((f.text.as_str(), f.metadata.row)),
                    _ => None,
                })
            })
        else {
            continue;
        };
        let Ok(alias) = crate::frontend::formulation::parse_expression_alias(raw_text) else {
            continue;
        };
        let signatures: Vec<String> = match &alias.lhs {
            ExpressionAliasLhs::Command(header) => shapes_for_command_header_node(header)
                .into_iter()
                .map(|shape| shape.shape.signature)
                .collect(),
            ExpressionAliasLhs::InfixCommand(header) => shapes_for_infix_command_header(header)
                .into_iter()
                .map(|shape| shape.shape.signature)
                .collect(),
            _ => continue,
        };

        let line_start = line_starts.get(alias_row).copied().unwrap_or(0);
        let entry_start = source[line_start..]
            .find(raw_text)
            .map(|rel| line_start + rel)
            .or_else(|| {
                let first_line = raw_text.lines().next().unwrap_or(raw_text);
                source[line_start..]
                    .find(first_line)
                    .map(|rel| line_start + rel)
            })
            .unwrap_or(line_start);

        if let Some(arrow_rel) = raw_text.find(":=>") {
            let rhs_start = entry_start + arrow_rel + 3;
            let rhs_end = entry_start + raw_text.len();
            if offset >= rhs_start && offset <= rhs_end {
                continue;
            }
            let lhs_slice = &raw_text[..arrow_rel];
            let slash_abs = lhs_slice
                .find('\\')
                .map(|rel| entry_start + rel)
                .unwrap_or(entry_start);
            let row = match line_starts.binary_search(&slash_abs) {
                Ok(r) => r,
                Err(next) => next.saturating_sub(1),
            };
            let column = slash_abs.saturating_sub(line_starts[row]);
            for signature in signatures {
                defs.push(LocalAliasDefinition {
                    signature,
                    row,
                    column,
                });
            }
        }
    }

    defs
}

/// The signature of the command occurrence covering `offset`. Every `\` in
/// `source` is a candidate command start; a candidate wins when its matched
/// extent `[start, end)` contains the cursor. Ties prefer the start closest to
/// the cursor (the innermost command, when one is nested inside another's
/// argument), then the longer — more specific — signature.
fn signature_at_offset(
    source: &str,
    offset: usize,
    registry: &SignatureRegistry,
    local_defs: &[LocalAliasDefinition],
) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for (start, _) in source.match_indices('\\') {
        if start > offset {
            break;
        }
        let candidates = registry
            .definitions
            .keys()
            .map(String::as_str)
            .chain(local_defs.iter().map(|def| def.signature.as_str()));
        for signature in candidates {
            let Some(end) = signature_match_end(source, start, signature) else {
                continue;
            };
            if offset >= end {
                continue;
            }
            let better = match best {
                None => true,
                Some((best_start, best_signature)) => {
                    start > best_start
                        || (start == best_start && signature.len() > best_signature.len())
                }
            };
            if better {
                best = Some((start, signature));
            }
        }
    }
    best.map(|(_, signature)| signature.to_string())
}

/// Resolves go-to-definition for an undeclared refined command occurrence such
/// as `\(nonempty)::set.of.sets` or `\(continuous, bounded)::function:on{A}:to{B}`
/// or `A \:(nonempty)::subset:/ B`.
///
/// Clicking on the base type after `::` resolves to the base definition
/// (`\set.of.sets`); clicking on an adjective before `::` resolves to the
/// `Refines:` definition on the base or its ancestor supertype (`\(nonempty)::set`).
fn inherited_refined_signature_at_offset(
    source: &str,
    offset: usize,
    registry: &SignatureRegistry,
) -> Option<String> {
    let starts: Vec<usize> = source
        .match_indices('\\')
        .map(|(start, _)| start)
        .take_while(|start| *start <= offset)
        .collect();

    for start in starts.into_iter().rev() {
        let rest = &source[start..];
        if rest.starts_with("\\:") {
            if let Some(sig) =
                resolve_inherited_infix_spec_at_offset(source, start, offset, registry)
            {
                return Some(sig);
            }
            continue;
        }

        let end = scan_refined_command_token_end(source, start);
        if offset >= end {
            continue;
        }
        let token = &source[start..end];
        let Some(sep_rel) = find_last_top_level_double_colon(token) else {
            continue;
        };
        let Ok(TypeExpression::RefinedCommand(command)) =
            crate::frontend::formulation::parse_type_expression(token, true)
        else {
            continue;
        };
        let base_shape = shape_for_refined_command_base(&command);

        if offset >= start + sep_rel + 2 {
            if registry.definitions.contains_key(&base_shape.signature) {
                return Some(base_shape.signature);
            }
            continue;
        }

        let selected_part = select_refined_part_for_offset(
            &source[start..start + sep_rel],
            offset.saturating_sub(start),
            &command.parts,
        );
        if let Some(part) = selected_part {
            let part_shape = shape_for_refined_command_part(&command, part);
            if registry.definitions.contains_key(&part_shape.signature) {
                return Some(part_shape.signature);
            }
            if let Some(prefix) = refined_signature_prefix(&part_shape.signature)
                && let Some((_, def)) =
                    resolve_inherited_refinement_definition(&base_shape.signature, &prefix, registry)
            {
                return Some(def.shape.signature.clone());
            }
        }
        if registry.definitions.contains_key(&base_shape.signature) {
            return Some(base_shape.signature);
        }
    }

    None
}

fn resolve_inherited_infix_spec_at_offset(
    source: &str,
    start: usize,
    offset: usize,
    registry: &SignatureRegistry,
) -> Option<String> {
    let rest = &source[start..];
    let end_rel = find_infix_spec_closing(rest)?;
    let end = start + end_rel;
    if offset >= end {
        return None;
    }
    let token = &source[start..end];
    let sep_rel = find_last_top_level_double_colon(token)?;
    let normalized = token
        .strip_suffix("?:/")
        .map(|prefix| format!("{prefix}:/"))
        .unwrap_or_else(|| token.to_owned());
    let wrapped_decl = format!("a {normalized} b");
    let Ok(statement) = crate::frontend::formulation::parse_refined_declaration_statement(&wrapped_decl)
    else {
        return None;
    };
    let Some(DeclarationRelation::InfixSpec { spec, .. }) = statement.relation else {
        return None;
    };
    let refinement = spec.refinement.as_ref()?;
    let mut base_spec = spec.clone();
    base_spec.refinement = None;
    let base_sig = shape_for_infix_spec(&base_spec).signature;

    if offset >= start + sep_rel + 2 {
        return registry.definitions.contains_key(&base_sig).then_some(base_sig);
    }

    let selected_part = select_refined_part_for_offset(
        &source[start..start + sep_rel],
        offset.saturating_sub(start),
        &refinement.parts,
    );
    if let Some(part) = selected_part {
        let mut prefix = String::new();
        if let Some(p) = &refinement.prefix_chain {
            prefix.push_str(&format_chain(p));
            prefix.push_str("::");
        }
        prefix.push_str(&format_chain(&part.chain));
        let mut dummy_args = Vec::new();
        add_expression_tail(&mut prefix, &mut dummy_args, &part.tail);

        let direct_body = base_sig
            .strip_prefix("\\:")
            .and_then(|s| s.strip_suffix(":/"))
            .unwrap_or(&base_sig);
        let direct_sig = format!("\\:{prefix}::{direct_body}:/");
        if registry.definitions.contains_key(&direct_sig) {
            return Some(direct_sig);
        }
        if let Some((_, def)) = resolve_inherited_refinement_definition(&base_sig, &prefix, registry)
        {
            return Some(def.shape.signature.clone());
        }
    }
    registry.definitions.contains_key(&base_sig).then_some(base_sig)
}

fn find_infix_spec_closing(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut i = 2; // skip `\:`
    while i < bytes.len() {
        match bytes[i] {
            b'\n' | b'\r' => return None,
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b':' if brace_depth == 0 && paren_depth == 0 && bytes.get(i + 1) == Some(&b'/') => {
                return Some(i + 2);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn scan_refined_command_token_end(source: &str, start: usize) -> usize {
    let bytes = source.as_bytes();
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => brace_depth += 1,
            b'}' if brace_depth > 0 => brace_depth -= 1,
            b'(' => paren_depth += 1,
            b')' if paren_depth > 0 => paren_depth -= 1,
            b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b')' | b'}'
                if brace_depth == 0 && paren_depth == 0 =>
            {
                break;
            }
            _ => {}
        }
        i += 1;
    }
    i
}

fn find_last_top_level_double_colon(token: &str) -> Option<usize> {
    let bytes = token.as_bytes();
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut last = None;
    let mut i = 0;
    while i + 1 < bytes.len() {
        match bytes[i] {
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b':' if brace_depth == 0
                && paren_depth == 0
                && bytes[i + 1] == b':'
                && bytes.get(i + 2) != Some(&b'=') =>
            {
                last = Some(i);
                i += 2;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    last
}

fn select_refined_part_for_offset<'a>(
    prefix_slice: &str,
    rel_offset: usize,
    parts: &'a [RefinedExpressionPart],
) -> Option<&'a RefinedExpressionPart> {
    if parts.len() <= 1 {
        return parts.first();
    }
    // Split the parenthesized list at top-level commas to find which part owns `rel_offset`.
    let open = prefix_slice.rfind('(')?;
    let close = prefix_slice[open..].rfind(')').map(|pos| open + pos)?;
    let inner = &prefix_slice[open + 1..close];
    let mut part_index = 0usize;
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    let mut seg_start = open + 1;
    for (idx, byte) in inner.bytes().enumerate() {
        let abs = open + 1 + idx;
        match byte {
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b',' if brace_depth == 0 && paren_depth == 0 => {
                if rel_offset >= seg_start && rel_offset <= abs {
                    return parts.get(part_index);
                }
                part_index += 1;
                seg_start = abs + 1;
            }
            _ => {}
        }
    }
    parts.get(part_index).or_else(|| parts.first())
}

// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(path: &str, source: &str) -> ParsedSourceFile {
        let mut event_log = EventLog::new();
        let document = parse_document(source, &mut event_log);
        ParsedSourceFile {
            path: PathBuf::from(path),
            source: source.to_string(),
            document,
            item_ids: top_level_item_ids(source),
            view_metadata: SourceFileViewMetadata::default(),
            proto_groups: None,
        }
    }

    /// Byte offset of the first occurrence of `needle` in `source`, offset by
    /// `within` bytes into that occurrence.
    fn offset_of(source: &str, needle: &str, within: usize) -> usize {
        source.find(needle).expect("needle present") + within
    }

    #[test]
    fn resolves_command_in_same_file_to_its_heading() {
        let source = "[\\function:on{A}:to{B}]\nDeclares: f\nId: \"x\"\n\n\
                      Theorem:\nthen: \\function:on{x + 1}:to{abc}\nId: \"y\"\n";
        let files = vec![parsed("a.mlg", source)];
        // cursor on the `to` label of the usage
        let cursor = offset_of(source, "\\function:on{x + 1}", 13);
        let site = find_definition(&files, source, cursor).expect("resolves");
        assert_eq!(site.path, PathBuf::from("a.mlg"));
        assert_eq!(site.row, 0); // the `[\function...]` heading line
        assert_eq!(site.column, 1); // the `\` just after `[`
    }

    #[test]
    fn resolves_from_inside_an_argument() {
        let source = "[\\function:on{A}:to{B}]\nDeclares: f\nId: \"x\"\n\n\
                      Theorem:\nthen: \\function:on{x + 1}:to{abc}\nId: \"y\"\n";
        let files = vec![parsed("a.mlg", source)];
        // cursor sitting inside `{x + 1}`
        let cursor = offset_of(source, "{x + 1}", 3);
        let site = find_definition(&files, source, cursor).expect("resolves");
        assert_eq!(site.row, 0);
        assert_eq!(site.column, 1);
    }

    #[test]
    fn resolves_across_files() {
        let axioms = "[\\set]\nDeclares: S\nId: \"11111111-1111-4111-8111-111111111111\"\n";
        let usage = "Theorem:\nthen: x is \\set\nId: \"22222222-2222-4222-8222-222222222222\"\n";
        let files = vec![parsed("axioms.mlg", axioms), parsed("thm.mlg", usage)];
        let cursor = offset_of(usage, "\\set", 2);
        let site = find_definition(&files, usage, cursor).expect("resolves cross-file");
        assert_eq!(site.path, PathBuf::from("axioms.mlg"));
        assert_eq!(site.row, 0);
    }

    #[test]
    fn returns_none_off_a_command() {
        let source = "[\\set]\nDeclares: S\nId: \"x\"\n";
        let files = vec![parsed("a.mlg", source)];
        // cursor on the `Declares` keyword, not a command, even though `\set`
        // is a known signature
        let cursor = offset_of(source, "Declares", 2);
        assert_eq!(find_definition(&files, source, cursor), None);
    }

    #[test]
    fn returns_none_for_unknown_command() {
        let source = "Theorem:\nthen: \\undefined:thing{x}\nId: \"x\"\n";
        let files = vec![parsed("a.mlg", source)];
        let cursor = offset_of(source, "\\undefined", 3);
        assert_eq!(find_definition(&files, source, cursor), None);
    }

    #[test]
    fn resolves_innermost_nested_command() {
        // `\set` appears inside the argument of `\domain{...}`; clicking on the
        // inner `\set` resolves to `\set`, not the enclosing `\domain`.
        let source = "[\\set]\nDeclares: S\nId: \"a\"\n\n\
                      [\\domain{R}]\nDefines: D\nId: \"b\"\n\n\
                      Theorem:\nthen: \\domain{\\set}\nId: \"c\"\n";
        let files = vec![parsed("a.mlg", source)];
        let inner = offset_of(source, "\\domain{\\set}", 8) + 2; // onto the inner `\set`
        let site = find_definition(&files, source, inner).expect("resolves inner");
        // The `\set` heading is the first heading (row 0); `\domain` is lower.
        assert_eq!(site.row, 0);
    }

    #[test]
    fn resolves_refined_command() {
        let def = "[\\(inductive)::set]\nRefines: A\nId: \"a\"\n";
        let usage = "Theorem:\nthen: A is \\(inductive)::set\nId: \"b\"\n";
        let files = vec![parsed("def.mlg", def), parsed("thm.mlg", usage)];
        let cursor = offset_of(usage, "\\(inductive)::set", 14); // on the `set` tail
        let site = find_definition(&files, usage, cursor).expect("resolves refined");
        assert_eq!(site.path, PathBuf::from("def.mlg"));
        assert_eq!(site.row, 0);
    }

    #[test]
    fn resolves_infix_spec_command() {
        let def = "[m \\:less.than:/ n]\nDeclares: R\nId: \"a\"\n";
        let usage = "Theorem:\nthen: a \\:less.than:/ b\nId: \"b\"\n";
        let files = vec![parsed("def.mlg", def), parsed("thm.mlg", usage)];
        let cursor = offset_of(usage, "\\:less.than", 3); // inside the operator
        let site = find_definition(&files, usage, cursor).expect("resolves infix spec");
        assert_eq!(site.path, PathBuf::from("def.mlg"));
        assert_eq!(site.row, 0);
    }

    #[test]
    fn resolves_refined_infix_spec_command() {
        let def = "[A \\:(nonempty)::subset:/ B]\nRefines: A\nId: \"a\"\n";
        let usage = "Theorem:\ngiven: X' \\:(nonempty)::subset:/ X\nthen: X = X\nId: \"b\"\n";
        let files = vec![parsed("def.mlg", def), parsed("thm.mlg", usage)];
        let cursor = offset_of(usage, "\\:(nonempty)::subset:/", 15);
        let site = find_definition(&files, usage, cursor).expect("resolves refined infix spec");
        assert_eq!(site.path, PathBuf::from("def.mlg"));
        assert_eq!(site.row, 0);
    }

    #[test]
    fn resolves_infix_command_with_optional_tail_arguments() {
        let source = concat!(
            "[A \\.set.intersect./ B]\n",
            "Defines: C := A \\.bounded.set.intersect:in{U}./ B\n",
            "Id: \"a\"\n\n",
            "[A \\.bounded.set.intersect:?in{U}./ B]\n",
            "Defines: C\n",
            "Id: \"b\"\n\n",
            "Theorem:\n",
            "then: A \\.bounded.set.intersect./ B\n",
            "Id: \"c\"\n",
        );
        let files = vec![parsed("sets.mlg", source)];

        // Cursor on head chain (`bounded`) of usage with `:in{U}`
        let cursor_head = offset_of(source, "\\.bounded.set.intersect:in{U}./", 3);
        let site = find_definition(&files, source, cursor_head)
            .expect("resolves infix command with tail argument");
        assert_eq!(site.path, PathBuf::from("sets.mlg"));
        assert_eq!(site.row, 4);
        assert_eq!(site.column, 3);

        // Cursor on tail label (`in`) of usage with `:in{U}`
        let cursor_tail = offset_of(source, ":in{U}./", 2);
        let site = find_definition(&files, source, cursor_tail)
            .expect("resolves infix command from tail label");
        assert_eq!(site.row, 4);
        assert_eq!(site.column, 3);

        // Cursor on usage that omits the optional `:in{U}` tail
        let cursor_omitted = offset_of(source, "\\.bounded.set.intersect./", 5);
        let site = find_definition(&files, source, cursor_omitted)
            .expect("resolves infix command with omitted optional tail");
        assert_eq!(site.row, 4);
        assert_eq!(site.column, 3);
    }

    #[test]
    fn resolves_infix_command_with_head_arguments() {
        let def = "[A \\.op{X}./ B]\nDefines: C\nId: \"a\"\n";
        let usage = "Theorem:\nthen: A \\.op{Y}./ B\nId: \"b\"\n";
        let files = vec![parsed("def.mlg", def), parsed("thm.mlg", usage)];
        let cursor = offset_of(usage, "\\.op{Y}./", 3);
        let site = find_definition(&files, usage, cursor)
            .expect("resolves infix command with head argument");
        assert_eq!(site.path, PathBuf::from("def.mlg"));
        assert_eq!(site.row, 0);
        assert_eq!(site.column, 3);
    }

    #[test]
    fn resolves_nested_command_inside_infix_command_argument() {
        let source = concat!(
            "[\\set]\nDeclares: S\nId: \"a\"\n\n",
            "[A \\.bounded.set.intersect:?in{U}./ B]\nDefines: C\nId: \"b\"\n\n",
            "Theorem:\nthen: A \\.bounded.set.intersect:in{\\set}./ B\nId: \"c\"\n",
        );
        let files = vec![parsed("sets.mlg", source)];

        // Cursor on outer infix command resolves to its heading
        let outer = offset_of(source, "\\.bounded.set.intersect:in{\\set}./", 4);
        let outer_site = find_definition(&files, source, outer).expect("resolves outer infix");
        assert_eq!(outer_site.row, 4);

        // Cursor on inner `\set` resolves to `\set`
        let inner = offset_of(source, "{\\set}./", 2);
        let inner_site = find_definition(&files, source, inner).expect("resolves inner \\set");
        assert_eq!(inner_site.row, 0);
    }

    #[test]
    fn resolves_inherited_refined_command_adjective_and_base() {
        let defs = concat!(
            "[\\set]\nDeclares: X\nId: \"a\"\n\n",
            "[\\(nonempty)::set]\nRefines: X\nId: \"b\"\n\n",
            "[\\set.of.sets]\nDeclares: X is \\set\nId: \"c\"\n",
        );
        let usage = "Theorem:\ngiven: Fc is \\(nonempty)::set.of.sets\nthen: Fc = Fc\nId: \"d\"\n";
        let files = vec![parsed("defs.mlg", defs), parsed("thm.mlg", usage)];

        // Cursor on `nonempty` jumps to `[\(nonempty)::set]` (row 4).
        let adj_cursor = offset_of(usage, "\\(nonempty)::set.of.sets", 4);
        let adj_site = find_definition(&files, usage, adj_cursor)
            .expect("resolves inherited refinement adjective");
        assert_eq!(adj_site.path, PathBuf::from("defs.mlg"));
        assert_eq!(adj_site.row, 4);

        // Cursor on `set.of.sets` jumps to `[\set.of.sets]` (row 8).
        let base_cursor = offset_of(usage, "::set.of.sets", 4);
        let base_site =
            find_definition(&files, usage, base_cursor).expect("resolves inherited refinement base");
        assert_eq!(base_site.path, PathBuf::from("defs.mlg"));
        assert_eq!(base_site.row, 8);
    }

    #[test]
    fn resolves_inherited_refined_infix_spec_adjective() {
        let defs = concat!(
            "[\\set]\nDeclares: X\nId: \"a\"\n\n",
            "[\\(nonempty)::set]\nRefines: X\nId: \"b\"\n\n",
            "[A \\:subset:/ B]\nDeclares: A is \\set\nwhen: B is \\set\nId: \"c\"\n",
        );
        let usage =
            "Theorem:\ngiven:\n. X is \\set\n. X' \\:(nonempty)::subset:/ X\nthen: X = X\nId: \"d\"\n";
        let files = vec![parsed("defs.mlg", defs), parsed("thm.mlg", usage)];

        let adj_cursor = offset_of(usage, "\\:(nonempty)::subset:/", 5);
        let adj_site = find_definition(&files, usage, adj_cursor)
            .expect("resolves inherited infix spec refinement");
        assert_eq!(adj_site.path, PathBuf::from("defs.mlg"));
        assert_eq!(adj_site.row, 4);

        let base_cursor = offset_of(usage, "::subset:/", 4);
        let base_site = find_definition(&files, usage, base_cursor)
            .expect("resolves inherited infix spec base");
        assert_eq!(base_site.path, PathBuf::from("defs.mlg"));
        assert_eq!(base_site.row, 8);
    }

    #[test]
    fn resolves_local_command_and_infix_aliases_and_overrides_global_definitions() {
        let source = concat!(
            "[\\set]\nDeclares: S\nId: \"11111111-1111-4111-8111-111111111111\"\n\n",
            "[A \\.set.union./ B]\nDefines: C\nwhen: A, B is \\set\nId: \"22222222-2222-4222-8222-222222222222\"\n\n",
            "[A \\.set.intersect./ B]\nDefines: C\nwhen: A, B is \\set\nId: \"33333333-3333-4333-8333-333333333333\"\n\n",
            "[A \\.cap./ B]\nEquivalent:\nwhen: A, B is \\set\nto:\n. A \\.set.intersect./ B\nId: \"44444444-4444-4444-8444-444444444444\"\n\n",
            "[\\de.morgans.laws]\n",
            "Theorem:\n",
            "given: A, B, C is \\set\n",
            "then:\n",
            ". (B \\.cup./ C) = B \\.cap./ C\n",
            "Appendix:\n",
            ". aliases:\n",
            "  . alias: A \\.cup./ B :=> A \\.set.union./ B\n",
            "  . alias: A \\.cap./ B :=> A \\.set.intersect./ B\n",
            "Id: \"55555555-5555-4555-8555-555555555555\"\n\n",
            "Theorem:\n",
            "given: A, B is \\set\n",
            "then: A \\.cap./ B = A \\.cap./ B\n",
            "Id: \"66666666-6666-4666-8666-666666666666\"\n",
        );
        let files = vec![parsed("sets.mlg", source)];

        // In de.morgans.laws, `\.cup./` resolves to its local alias line.
        let cup_use = offset_of(source, "(B \\.cup./ C)", 5);
        let cup_site = find_definition(&files, source, cup_use).expect("resolves local cup");
        let cup_alias_row = source
            .lines()
            .position(|line| line.contains(". alias: A \\.cup./ B"))
            .unwrap();
        assert_eq!(cup_site.path, PathBuf::from("sets.mlg"));
        assert_eq!(cup_site.row, cup_alias_row);

        // In de.morgans.laws, `\.cap./` overrides global `[A \.cap./ B]` and resolves to the local alias line.
        let cap_use = offset_of(source, "= B \\.cap./ C", 6);
        let cap_site = find_definition(&files, source, cap_use).expect("resolves local cap");
        let cap_alias_row = source
            .lines()
            .position(|line| line.contains(". alias: A \\.cap./ B"))
            .unwrap();
        assert_eq!(cap_site.row, cap_alias_row);

        // On the RHS of `. alias: A \.cap./ B :=> A \.set.intersect./ B`, `\.set.intersect./` resolves globally.
        let rhs_use = source.rfind("\\.set.intersect./").unwrap() + 3;
        let rhs_site = find_definition(&files, source, rhs_use).expect("resolves alias RHS");
        let global_intersect_row = source
            .lines()
            .position(|line| line == "[A \\.set.intersect./ B]")
            .unwrap();
        assert_eq!(rhs_site.row, global_intersect_row);

        // In the second theorem (without local aliases), `\.cap./` resolves to the global `[A \.cap./ B]`.
        let other_cap_use = offset_of(source, "then: A \\.cap./ B", 10);
        let other_cap_site =
            find_definition(&files, source, other_cap_use).expect("resolves global cap");
        let global_cap_row = source
            .lines()
            .position(|line| line == "[A \\.cap./ B]")
            .unwrap();
        assert_eq!(other_cap_site.row, global_cap_row);
    }

    #[test]
    fn resolves_self_overriding_alias_rhs_to_global_command() {
        let source = concat!(
            "[\\foo{x, y}]\nDefines: z\nId: \"11111111-1111-4111-8111-111111111111\"\n\n",
            "Theorem:\n",
            "given: a, b is \\\\expression\n",
            "then: \\foo{a} = \\foo{a}\n",
            "Appendix:\n",
            ". aliases:\n",
            "  . alias: \\foo{x} :=> \\foo{x, b}\n",
            "Id: \"22222222-2222-4222-8222-222222222222\"\n",
        );
        let files = vec![parsed("a.mlg", source)];

        // In the body, `\foo{a}` jumps to the local `. alias:` line.
        let body_use = offset_of(source, "then: \\foo{a}", 8);
        let body_site = find_definition(&files, source, body_use).expect("resolves local foo");
        let alias_row = source
            .lines()
            .position(|line| line.contains(". alias: \\foo{x}"))
            .unwrap();
        assert_eq!(body_site.row, alias_row);

        // On the alias RHS, `\foo{x, b}` skips the self-alias and jumps to global `[\foo{x, y}]`.
        let rhs_use = offset_of(source, "\\foo{x, b}", 2);
        let rhs_site = find_definition(&files, source, rhs_use).expect("resolves global foo");
        assert_eq!(rhs_site.row, 0);
    }
}
