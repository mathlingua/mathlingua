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
    let signature = signature_at_offset(&masked, offset, &registry)?;
    let entry = registry.definitions.get(&signature)?;
    let position = entry.position?;
    Some(DefinitionSite {
        path: entry.path.clone(),
        row: position.row,
        column: position.column,
    })
}

// =============================================================================

/// The signature of the command occurrence covering `offset`. Every `\` in
/// `source` is a candidate command start; a candidate wins when its matched
/// extent `[start, end)` contains the cursor. Ties prefer the start closest to
/// the cursor (the innermost command, when one is nested inside another's
/// argument), then the longer — more specific — signature.
fn signature_at_offset(
    source: &str,
    offset: usize,
    registry: &SignatureRegistry,
) -> Option<String> {
    let mut best: Option<(usize, &str)> = None;
    for (start, _) in source.match_indices('\\') {
        if start > offset {
            break;
        }
        for signature in registry.definitions.keys() {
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
}
