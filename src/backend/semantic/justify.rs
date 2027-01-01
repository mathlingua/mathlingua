use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::check::collect_document_definitions;
use super::euf::unwrap_expr;
use super::*;
use crate::frontend::formulation::parse_type_expression;

/// Maximum search nodes explored per failed obligation during `mlg justify`.
const MAX_SEARCH_NODES: usize = 2_000;

/// Metadata for a registered `Axiom:` or `Theorem:` item used both by `mlg check`
/// (single-step `by: \thm` verification & cycle detection) and by offline `mlg justify`.
#[derive(Clone, Debug)]
pub(super) struct RegisteredTheorem {
    pub(super) signature: String,
    pub(super) kind: DefinitionKind,
    pub(super) order_index: usize,
    pub(super) heading_parameters: Vec<String>,
    pub(super) given: Vec<DeclarationStatement>,
    pub(super) where_: Vec<Clause>,
    pub(super) then: Vec<Clause>,
    pub(super) iff: Vec<Clause>,
    pub(super) cited_justifications: Vec<String>,
    pub(super) local_aliases: Vec<ExpressionAlias>,
}

/// Recorded unsatisfied requirement collected during a justify check pass.
#[derive(Clone)]
pub(crate) struct FailedObligation {
    pub(crate) path: PathBuf,
    pub(crate) item_index: usize,
    pub(crate) item_signature: Option<String>,
    pub(crate) row: Option<usize>,
    pub(crate) existing_label: Option<String>,
    pub(crate) needs_nested_label: bool,
    pub(crate) context: TypeContext,
    pub(crate) goal_prop: PropFact,
    pub(crate) goal_text: String,
}

/// Extracted single-conclusion rule from an `Axiom:` or `Theorem:`.
#[derive(Clone, Debug)]
pub(super) struct ExtractedRule {
    pub(super) theorem_signature: String,
    pub(super) kind: DefinitionKind,
    pub(super) order_index: usize,
    pub(super) pattern_vars: HashSet<String>,
    pub(super) premises: Vec<PropFact>,
    pub(super) conclusion: PropFact,
    pub(super) head_key: String,
}

/// Synthesized justification proof tree emitted by `mlg justify`.
#[derive(Clone, Debug)]
pub(crate) enum ProofTree {
    InScope,
    Step {
        goal_text: String,
        theorem_signature: String,
        explicit_given: Vec<(String, String)>,
        children: Vec<ProofTree>,
    },
}

impl ProofTree {
    pub(crate) fn depth(&self) -> usize {
        match self {
            ProofTree::InScope => 0,
            ProofTree::Step { children, .. } => {
                1 + children.iter().map(ProofTree::depth).max().unwrap_or(0)
            }
        }
    }

    pub(crate) fn total_steps(&self) -> usize {
        match self {
            ProofTree::InScope => 0,
            ProofTree::Step { children, .. } => {
                1 + children.iter().map(ProofTree::total_steps).sum::<usize>()
            }
        }
    }
}

/// Collects theorem/axiom metadata from a top-level item into `SignatureRegistry`.
pub(super) fn register_theorem_item(
    item: &TopLevelItem,
    _path: &Path,
    registry: &mut SignatureRegistry,
) {
    let (kind, heading, given, where_, then, iff, justification, aliases) = match item {
        TopLevelItem::Axiom(group) => (
            DefinitionKind::Axiom,
            group.heading.as_ref(),
            group.given.as_ref(),
            group.where_.as_ref(),
            &group.then,
            group.iff.as_ref(),
            group.justification.as_ref(),
            group.aliases.as_ref(),
        ),
        TopLevelItem::Theorem(group) => (
            DefinitionKind::Theorem,
            group.heading.as_ref(),
            group.given.as_ref(),
            group.where_.as_ref(),
            &group.then,
            group.iff.as_ref(),
            group.justification.as_ref(),
            group.aliases.as_ref(),
        ),
        _ => return,
    };

    let Some(heading) = heading else {
        return;
    };

    let mut cited = Vec::new();
    if let Some(just) = justification {
        collect_justification_section_citations(just, &mut cited);
    }

    let local_aliases = collect_item_expression_aliases(aliases);
    for header_shape in shapes_for_header(heading) {
        let signature = header_shape.shape.signature.clone();
        let order_index = registry.theorem_items.len();
        registry.theorem_items.insert(
            signature.clone(),
            RegisteredTheorem {
                signature,
                kind,
                order_index,
                heading_parameters: header_shape.parameters,
                given: given
                    .map(|g| g.arguments.iter().cloned().collect())
                    .unwrap_or_default(),
                where_: where_
                    .map(|w| w.arguments.iter().cloned().collect())
                    .unwrap_or_default(),
                then: then.arguments.iter().cloned().collect(),
                iff: iff
                    .map(|i| i.arguments.iter().cloned().collect())
                    .unwrap_or_default(),
                cited_justifications: cited.clone(),
                local_aliases: local_aliases.clone(),
            },
        );
    }
}

fn collect_item_expression_aliases(section: Option<&AliasesSection>) -> Vec<ExpressionAlias> {
    section
        .into_iter()
        .flat_map(|s| &s.arguments)
        .filter_map(|item| match item {
            AliasItem::Alias(group) => match &group.alias.argument {
                AliasKind::Expression(alias) => Some(alias.clone()),
                AliasKind::SpecOperator(_) => None,
            },
        })
        .collect()
}

pub(super) fn collect_justification_section_citations(
    section: &JustificationSection,
    out: &mut Vec<String>,
) {
    for entry in &section.arguments {
        collect_proof_body_citations(&entry.proof, out);
    }
}

fn collect_proof_body_citations(proof: &JustificationProofBody, out: &mut Vec<String>) {
    match proof {
        JustificationProofBody::By { by, because } => {
            if let JustificationCitation::Expression(expr) = &by.citation
                && let ExpressionKind::Command(cmd) = &unwrap_expr(expr).kind
            {
                let sig = shape_for_command_expression(cmd).signature;
                if !out.contains(&sig) {
                    out.push(sig);
                }
            }
            if let Some(because) = because {
                for sub in &because.arguments {
                    collect_sub_proof_citations(sub, out);
                }
            }
        }
        JustificationProofBody::Because(because) => {
            for sub in &because.arguments {
                collect_sub_proof_citations(sub, out);
            }
        }
        JustificationProofBody::Unverified { .. } => {}
    }
}

fn collect_sub_proof_citations(sub: &JustificationSubProof, out: &mut Vec<String>) {
    match sub {
        JustificationSubProof::Have { proof, .. } => collect_proof_body_citations(proof, out),
        JustificationSubProof::ForwardChain(steps) => {
            for step in steps {
                collect_proof_body_citations(&step.proof, out);
            }
        }
    }
}

/// Computes the set of theorems/axioms involved in cyclic justification graphs
/// (excluding direct self-justification, which is reported separately) and maps
/// each cyclic signature to a readable cycle path.
pub(super) fn compute_justification_cycles(
    registry: &SignatureRegistry,
) -> rustc_hash::FxHashMap<String, String> {
    let mut cycles = rustc_hash::FxHashMap::default();
    let mut names: Vec<&String> = registry.theorem_items.keys().collect();
    names.sort();

    for start in names {
        let mut stack = vec![start.clone()];
        let mut visited = HashSet::new();
        if let Some(path) = find_cycle_back_to(start, start, registry, &mut stack, &mut visited)
            && path.len() > 2
        {
            cycles.insert(start.clone(), path.join(" -> "));
        }
    }
    cycles
}

fn find_cycle_back_to(
    start: &str,
    current: &str,
    registry: &SignatureRegistry,
    stack: &mut Vec<String>,
    visited: &mut HashSet<String>,
) -> Option<Vec<String>> {
    let Some(item) = registry.theorem_items.get(current) else {
        return None;
    };
    for next in &item.cited_justifications {
        let resolved = resolve_theorem_signature_by_name(next, registry).unwrap_or(next.as_str());
        if resolved == start {
            let mut path = stack.clone();
            path.push(start.to_owned());
            return Some(path);
        }
        if visited.insert(resolved.to_owned()) {
            stack.push(resolved.to_owned());
            if let Some(found) = find_cycle_back_to(start, resolved, registry, stack, visited) {
                return Some(found);
            }
            stack.pop();
        }
    }
    None
}

fn resolve_theorem_signature_by_name<'a>(
    sig: &'a str,
    registry: &'a SignatureRegistry,
) -> Option<&'a str> {
    if registry.theorem_items.contains_key(sig) {
        return Some(sig);
    }
    None
}

/// Computes the set of theorems/axioms that transitively depend on `target`
/// via `Appendix: . justification:` citations, so `mlg justify` never creates a cycle.
pub(super) fn transitive_dependents_of(
    target: &str,
    registry: &SignatureRegistry,
) -> HashSet<String> {
    let mut reverse_edges: HashMap<&str, Vec<&str>> = HashMap::new();
    for (sig, item) in &registry.theorem_items {
        for cited in &item.cited_justifications {
            reverse_edges
                .entry(cited.as_str())
                .or_default()
                .push(sig.as_str());
        }
    }
    let mut result = HashSet::new();
    let mut queue = std::collections::VecDeque::new();
    result.insert(target.to_owned());
    queue.push_back(target);
    while let Some(cur) = queue.pop_front() {
        if let Some(parents) = reverse_edges.get(cur) {
            for &parent in parents {
                if result.insert(parent.to_owned()) {
                    queue.push_back(parent);
                }
            }
        }
    }
    result
}

// =============================================================================
// Simultaneous substitution & structural/EUF unification
// =============================================================================

fn is_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'\''
}

/// Replaces bare variable identifiers in `key` simultaneously according to `bindings`,
/// never corrupting command names (`\foo.x`) or member paths (`G.x`).
pub(super) fn substitute_key_simultaneous(
    key: &str,
    bindings: &HashMap<String, String>,
) -> String {
    if bindings.is_empty() {
        return key.to_owned();
    }
    let bytes = key.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        // Skip quoted strings verbatim.
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < len {
                i += 1;
            }
            out.push_str(&key[start..i]);
            continue;
        }
        // Skip command tokens (`\foo.bar`, `\:subset:/`, `\.op./`, `\\builtin`).
        if bytes[i] == b'\\' {
            let start = i;
            i += 1;
            if i < len && bytes[i] == b'\\' {
                i += 1;
            }
            while i < len
                && (is_ident_char(bytes[i])
                    || matches!(bytes[i], b'.' | b':' | b'/' | b'?'))
            {
                i += 1;
            }
            out.push_str(&key[start..i]);
            continue;
        }
        // Check identifier token.
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let prev_is_member_dot = i > 0
                && bytes[i - 1] == b'.'
                && !(i >= 3 && &bytes[i - 3..i] == b"...");
            let start = i;
            i += 1;
            while i < len && is_ident_char(bytes[i]) {
                i += 1;
            }
            let ident = &key[start..i];
            if !prev_is_member_dot
                && let Some(replacement) = bindings.get(ident)
            {
                let needs_parens = needs_grouping_in_context(replacement, bytes, start, i);
                if needs_parens {
                    out.push('(');
                    out.push_str(replacement);
                    out.push(')');
                } else {
                    out.push_str(replacement);
                }
            } else {
                out.push_str(ident);
            }
            continue;
        }
        let ch = key[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn needs_grouping_in_context(
    replacement: &str,
    full: &[u8],
    start: usize,
    end: usize,
) -> bool {
    let trimmed = replacement.trim();
    if trimmed.is_empty() || (trimmed.starts_with('(') && trimmed.ends_with(')')) {
        return false;
    }
    let has_space_or_op = trimmed.contains(' ');
    if !has_space_or_op {
        return false;
    }
    // If the entire expression is just this variable, no grouping needed.
    let before = full[..start].iter().rposition(|b| !b.is_ascii_whitespace());
    let after = full[end..].iter().position(|b| !b.is_ascii_whitespace());
    match (before.map(|idx| full[idx]), after.map(|idx| full[end + idx])) {
        (None, None) => false,
        (Some(b'{'), Some(b'}' | b',' | b';'))
        | (Some(b'('), Some(b')' | b','))
        | (Some(b','), Some(b',' | b')' | b'}')) => false,
        _ => true,
    }
}

pub(super) fn substitute_type_fact(
    fact: &TypeFact,
    bindings: &HashMap<String, String>,
) -> TypeFact {
    match fact {
        TypeFact::Is {
            subject,
            ty,
            signature,
        } => {
            let new_subject = substitute_key_simultaneous(subject, bindings);
            let new_ty = substitute_key_simultaneous(ty, bindings);
            let new_sig = if let Some(rep) = bindings.get(signature) {
                extract_type_signature(rep).unwrap_or_else(|| rep.clone())
            } else {
                signature.clone()
            };
            TypeFact::Is {
                subject: new_subject,
                ty: new_ty,
                signature: new_sig,
            }
        }
        TypeFact::RefinedIs {
            subject,
            ty,
            signature,
            base_ty,
            base_signature,
        } => TypeFact::RefinedIs {
            subject: substitute_key_simultaneous(subject, bindings),
            ty: substitute_key_simultaneous(ty, bindings),
            signature: signature.clone(),
            base_ty: substitute_key_simultaneous(base_ty, bindings),
            base_signature: base_signature.clone(),
        },
        TypeFact::Spec {
            subject,
            operator,
            target,
        } => TypeFact::Spec {
            subject: substitute_key_simultaneous(subject, bindings),
            operator: operator.clone(),
            target: substitute_key_simultaneous(target, bindings),
        },
        TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        } => TypeFact::InfixSpec {
            subject: substitute_key_simultaneous(subject, bindings),
            signature: signature.clone(),
            args: args
                .iter()
                .map(|a| substitute_key_simultaneous(a, bindings))
                .collect(),
            target: substitute_key_simultaneous(target, bindings),
        },
        TypeFact::MemberOf {
            subject,
            collection,
        } => TypeFact::MemberOf {
            subject: substitute_key_simultaneous(subject, bindings),
            collection: substitute_key_simultaneous(collection, bindings),
        },
        TypeFact::FunctionType {
            subject,
            inputs,
            output,
            variadic_input,
        } => TypeFact::FunctionType {
            subject: substitute_key_simultaneous(subject, bindings),
            inputs: inputs
                .iter()
                .map(|s| substitute_fn_spec(s, bindings))
                .collect(),
            output: substitute_fn_spec(output, bindings),
            variadic_input: *variadic_input,
        },
    }
}

fn substitute_fn_spec(
    spec: &FunctionTypeFactSpec,
    bindings: &HashMap<String, String>,
) -> FunctionTypeFactSpec {
    match spec {
        FunctionTypeFactSpec::Is { ty, signature } => FunctionTypeFactSpec::Is {
            ty: substitute_key_simultaneous(ty, bindings),
            signature: bindings
                .get(signature)
                .and_then(|r| extract_type_signature(r))
                .unwrap_or_else(|| signature.clone()),
        },
        FunctionTypeFactSpec::Spec { operator, target } => FunctionTypeFactSpec::Spec {
            operator: operator.clone(),
            target: substitute_key_simultaneous(target, bindings),
        },
    }
}

pub(super) fn substitute_prop_fact(
    fact: &PropFact,
    bindings: &HashMap<String, String>,
) -> PropFact {
    match fact {
        PropFact::Type(tf) => PropFact::Type(substitute_type_fact(tf, bindings)),
        PropFact::Eq { left, right } => PropFact::Eq {
            left: substitute_key_simultaneous(left, bindings),
            right: substitute_key_simultaneous(right, bindings),
        },
        PropFact::Neq { left, right } => PropFact::Neq {
            left: substitute_key_simultaneous(left, bindings),
            right: substitute_key_simultaneous(right, bindings),
        },
        PropFact::Not(inner) => PropFact::Not(Box::new(substitute_prop_fact(inner, bindings))),
        PropFact::AllOf(items) => PropFact::AllOf(
            items
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
        ),
        PropFact::AnyOf(items) => PropFact::AnyOf(
            items
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
        ),
        PropFact::OneOf(items) => PropFact::OneOf(
            items
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
        ),
        PropFact::If {
            premises,
            conclusions,
        } => PropFact::If {
            premises: premises
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
            conclusions: conclusions
                .iter()
                .map(|c| substitute_prop_fact(c, bindings))
                .collect(),
        },
        PropFact::Iff { left, right } => PropFact::Iff {
            left: Box::new(substitute_prop_fact(left, bindings)),
            right: Box::new(substitute_prop_fact(right, bindings)),
        },
        PropFact::Quantified {
            kind,
            arity,
            binder_facts,
            conditions,
            body,
        } => PropFact::Quantified {
            kind: *kind,
            arity: *arity,
            binder_facts: binder_facts
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
            conditions: conditions
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
            body: body
                .iter()
                .map(|p| substitute_prop_fact(p, bindings))
                .collect(),
        },
        PropFact::Atom(atom) => PropFact::Atom(match atom {
            AtomFact::Binary {
                operator,
                left,
                right,
            } => AtomFact::Binary {
                operator: operator.clone(),
                left: substitute_key_simultaneous(left, bindings),
                right: substitute_key_simultaneous(right, bindings),
            },
            AtomFact::Command { signature, args } => AtomFact::Command {
                signature: signature.clone(),
                args: args
                    .iter()
                    .map(|a| substitute_key_simultaneous(a, bindings))
                    .collect(),
            },
            AtomFact::InfixCommand { signature, args } => AtomFact::InfixCommand {
                signature: signature.clone(),
                args: args
                    .iter()
                    .map(|a| substitute_key_simultaneous(a, bindings))
                    .collect(),
            },
            AtomFact::FreshFor { symbol, target } => AtomFact::FreshFor {
                symbol: substitute_key_simultaneous(symbol, bindings),
                target: substitute_key_simultaneous(target, bindings),
            },
            AtomFact::Expr(s) => AtomFact::Expr(substitute_key_simultaneous(s, bindings)),
        }),
    }
}

fn extract_type_signature(ty_str: &str) -> Option<String> {
    if let Ok(ty) = parse_type_expression(ty_str, true) {
        match ty {
            TypeExpression::Command(cmd) => Some(shape_for_command_expression(&cmd).signature),
            TypeExpression::RefinedCommand(cmd) => {
                Some(shape_for_refined_command_expression(&cmd).signature)
            }
            TypeExpression::Builtin { chain, .. } => Some(format!("\\\\{}", format_chain(&chain))),
            TypeExpression::Parameter { name, .. } => Some(name),
            _ => None,
        }
    } else {
        None
    }
}

fn strip_outer_parens(s: &str) -> &str {
    let mut cur = s.trim();
    loop {
        if !(cur.starts_with('(') && cur.ends_with(')')) {
            return cur;
        }
        let mut depth = 0i32;
        let mut wraps_whole = true;
        for (idx, ch) in cur.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 && idx + 1 < cur.len() {
                        wraps_whole = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if wraps_whole && depth == 0 {
            cur = cur[1..cur.len() - 1].trim();
        } else {
            return cur;
        }
    }
}

fn is_bare_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '\'')
}

pub(super) fn unify_keys(
    pattern: &str,
    target: &str,
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    let pat = strip_outer_parens(pattern);
    let tgt = strip_outer_parens(target);

    if is_bare_ident(pat) && pattern_vars.contains(pat) {
        if let Some(existing) = bindings.get(pat) {
            return keys_equivalent(existing, tgt, ctx);
        }
        bindings.insert(pat.to_owned(), tgt.to_owned());
        return true;
    }

    if keys_equivalent(pat, tgt, ctx) && !key_mentions_any(pat, pattern_vars) {
        return true;
    }

    // Try structural unification as expressions.
    if let (Ok(pat_expr), Ok(tgt_expr)) = (parse_expression(pat), parse_expression(tgt))
        && unify_expressions(&pat_expr, &tgt_expr, pattern_vars, bindings, ctx)
    {
        return true;
    }

    // Try structural unification as type expressions (e.g. `\function:on{A}:to{B}` or `\(adj)::base{A}`).
    if let (Ok(pat_ty), Ok(tgt_ty)) = (
        parse_type_expression(pat, true),
        parse_type_expression(tgt, true),
    ) && unify_type_expressions(&pat_ty, &tgt_ty, pattern_vars, bindings, ctx)
    {
        return true;
    }

    // Try EUF-equivalent targets when the pattern is compound.
    if !ctx.euf.is_empty() {
        for alt in ctx.euf.equivalent_keys(tgt) {
            if alt == tgt {
                continue;
            }
            let mut trial = bindings.clone();
            if let (Ok(pat_expr), Ok(alt_expr)) = (parse_expression(pat), parse_expression(&alt))
                && unify_expressions(&pat_expr, &alt_expr, pattern_vars, &mut trial, ctx)
            {
                *bindings = trial;
                return true;
            }
        }
    }

    false
}

fn keys_equivalent(a: &str, b: &str, ctx: &TypeContext) -> bool {
    let a = strip_outer_parens(a);
    let b = strip_outer_parens(b);
    a == b
        || ctx.normalize_key(a) == ctx.normalize_key(b)
        || ctx.euf.are_equal_keys(a, b)
}

fn unify_expressions(
    pat: &Expression,
    tgt: &Expression,
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    let pat = unwrap_expr(pat);
    let tgt = unwrap_expr(tgt);

    if let ExpressionKind::Name(name) = &pat.kind
        && pattern_vars.contains(name)
    {
        let tgt_key = key_for_expression(tgt);
        if let Some(existing) = bindings.get(name) {
            return keys_equivalent(existing, &tgt_key, ctx);
        }
        bindings.insert(name.clone(), tgt_key);
        return true;
    }

    match (&pat.kind, &tgt.kind) {
        (ExpressionKind::Name(a), ExpressionKind::Name(b)) => keys_equivalent(a, b, ctx),
        (ExpressionKind::Operator(a), ExpressionKind::Operator(b)) => a.text == b.text,
        (
            ExpressionKind::Prefix {
                operator: op1,
                expression: e1,
            },
            ExpressionKind::Prefix {
                operator: op2,
                expression: e2,
            },
        ) => op1 == op2 && unify_expressions(e1, e2, pattern_vars, bindings, ctx),
        (
            ExpressionKind::Postfix {
                expression: e1,
                operator: op1,
            },
            ExpressionKind::Postfix {
                expression: e2,
                operator: op2,
            },
        ) => op1 == op2 && unify_expressions(e1, e2, pattern_vars, bindings, ctx),
        (
            ExpressionKind::Binary {
                left: l1,
                operator: op1,
                right: r1,
            },
            ExpressionKind::Binary {
                left: l2,
                operator: op2,
                right: r2,
            },
        ) => {
            op1 == op2
                && unify_expressions(l1, l2, pattern_vars, bindings, ctx)
                && unify_expressions(r1, r2, pattern_vars, bindings, ctx)
        }
        (
            ExpressionKind::FunctionCall {
                name: n1,
                arguments: a1,
            },
            ExpressionKind::FunctionCall {
                name: n2,
                arguments: a2,
            },
        ) => {
            a1.len() == a2.len()
                && unify_keys(n1, n2, pattern_vars, bindings, ctx)
                && a1
                    .iter()
                    .zip(a2)
                    .all(|(a, b)| unify_expressions(a, b, pattern_vars, bindings, ctx))
        }
        (ExpressionKind::Command(c1), ExpressionKind::Command(c2)) => {
            unify_command_expressions(c1, c2, pattern_vars, bindings, ctx)
        }
        (
            ExpressionKind::InfixCommand {
                left: l1,
                command: c1,
                right: r1,
            },
            ExpressionKind::InfixCommand {
                left: l2,
                command: c2,
                right: r2,
            },
        ) => {
            shape_for_infix_command(c1).signature == shape_for_infix_command(c2).signature
                && unify_expressions(l1, l2, pattern_vars, bindings, ctx)
                && unify_expressions(r1, r2, pattern_vars, bindings, ctx)
                && unify_expr_slices(
                    &infix_command_extra_args(c1),
                    &infix_command_extra_args(c2),
                    pattern_vars,
                    bindings,
                    ctx,
                )
        }
        (ExpressionKind::Tuple(t1), ExpressionKind::Tuple(t2)) => {
            t1.len() == t2.len()
                && t1.iter().zip(t2).all(|(a, b)| match (a, b) {
                    (
                        TupleExpressionElement::Expression(e1),
                        TupleExpressionElement::Expression(e2),
                    ) => unify_expressions(e1, e2, pattern_vars, bindings, ctx),
                    (
                        TupleExpressionElement::Operator(o1),
                        TupleExpressionElement::Operator(o2),
                    ) => o1.text == o2.text,
                    _ => false,
                })
        }
        (
            ExpressionKind::MemberAccess {
                owner: t1,
                name: m1,
            },
            ExpressionKind::MemberAccess {
                owner: t2,
                name: m2,
            },
        ) => m1 == m2 && unify_expressions(t1, t2, pattern_vars, bindings, ctx),
        (
            ExpressionKind::MemberCall {
                owner: t1,
                name: m1,
                arguments: a1,
            },
            ExpressionKind::MemberCall {
                owner: t2,
                name: m2,
                arguments: a2,
            },
        ) => {
            m1 == m2
                && a1.len() == a2.len()
                && unify_expressions(t1, t2, pattern_vars, bindings, ctx)
                && a1
                    .iter()
                    .zip(a2)
                    .all(|(x, y)| unify_expressions(x, y, pattern_vars, bindings, ctx))
        }
        (ExpressionKind::IndexedCall(i1), ExpressionKind::IndexedCall(i2)) => {
            i1.indices.len() == i2.indices.len()
                && unify_keys(&i1.target, &i2.target, pattern_vars, bindings, ctx)
                && i1
                    .indices
                    .iter()
                    .zip(&i2.indices)
                    .all(|(a, b)| unify_expressions(a, b, pattern_vars, bindings, ctx))
        }
        (ExpressionKind::SubsetCall(s1), ExpressionKind::SubsetCall(s2)) => match (s1, s2) {
            (
                SubsetCall::One {
                    target: t1,
                    first: f1,
                    ..
                },
                SubsetCall::One {
                    target: t2,
                    first: f2,
                    ..
                },
            ) => {
                unify_keys(t1, t2, pattern_vars, bindings, ctx)
                    && unify_keys(f1, f2, pattern_vars, bindings, ctx)
            }
            (
                SubsetCall::Two {
                    target: t1,
                    first: f1,
                    second: s1,
                    ..
                },
                SubsetCall::Two {
                    target: t2,
                    first: f2,
                    second: s2,
                    ..
                },
            ) => {
                unify_keys(t1, t2, pattern_vars, bindings, ctx)
                    && unify_keys(f1, f2, pattern_vars, bindings, ctx)
                    && unify_keys(s1, s2, pattern_vars, bindings, ctx)
            }
            _ => {
                let k1 = key_for_expression(pat);
                let k2 = key_for_expression(tgt);
                keys_equivalent(&k1, &k2, ctx)
            }
        },
        (
            ExpressionKind::ViewAs {
                expression: e1,
                target: t1,
                ..
            },
            ExpressionKind::ViewAs {
                expression: e2,
                target: t2,
                ..
            },
        ) => {
            unify_expressions(e1, e2, pattern_vars, bindings, ctx)
                && match (t1, t2) {
                    (Some(a), Some(b)) => unify_type_expressions(a, b, pattern_vars, bindings, ctx),
                    (None, None) => true,
                    _ => false,
                }
        }
        _ => {
            let pk = key_for_expression(pat);
            let tk = key_for_expression(tgt);
            keys_equivalent(&pk, &tk, ctx) && !key_mentions_any(&pk, pattern_vars)
        }
    }
}

fn unify_command_expressions(
    c1: &CommandExpression,
    c2: &CommandExpression,
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    if shape_for_command_expression(c1).signature != shape_for_command_expression(c2).signature {
        return false;
    }
    unify_expr_slices(
        &command_expr_all_args(c1),
        &command_expr_all_args(c2),
        pattern_vars,
        bindings,
        ctx,
    )
}

fn command_expr_all_args(c: &CommandExpression) -> Vec<&Expression> {
    let mut out = Vec::new();
    for g in &c.head_args {
        out.extend(g.expressions.iter());
    }
    for t in &c.tail {
        for g in &t.args {
            out.extend(g.expressions.iter());
        }
    }
    for p in &c.paren_args {
        out.extend(p.expressions.iter());
    }
    out
}

fn refined_command_expr_args(c: &RefinedCommandExpression) -> Vec<&Expression> {
    let mut out = Vec::new();
    for g in &c.head_args {
        out.extend(g.expressions.iter());
    }
    for t in &c.tail {
        for g in &t.args {
            out.extend(g.expressions.iter());
        }
    }
    for p in &c.paren_args {
        out.extend(p.expressions.iter());
    }
    out
}

fn infix_command_extra_args(c: &InfixCommand) -> Vec<&Expression> {
    let mut out = Vec::new();
    for g in &c.head_args {
        out.extend(g.expressions.iter());
    }
    for t in &c.tail {
        for g in &t.args {
            out.extend(g.expressions.iter());
        }
    }
    out
}

fn unify_expr_slices(
    a: &[&Expression],
    b: &[&Expression],
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| unify_expressions(x, y, pattern_vars, bindings, ctx))
}

fn unify_type_expressions(
    pat: &TypeExpression,
    tgt: &TypeExpression,
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    if let TypeExpression::Parameter { name, .. } = pat
        && pattern_vars.contains(name)
    {
        let tgt_key = key_for_type_expression_simple(tgt);
        if let Some(existing) = bindings.get(name) {
            return keys_equivalent(existing, &tgt_key, ctx);
        }
        bindings.insert(name.clone(), tgt_key);
        return true;
    }
    match (pat, tgt) {
        (TypeExpression::Command(c1), TypeExpression::Command(c2)) => {
            unify_command_expressions(c1, c2, pattern_vars, bindings, ctx)
        }
        (TypeExpression::RefinedCommand(c1), TypeExpression::RefinedCommand(c2)) => {
            shape_for_refined_command_expression(c1).signature
                == shape_for_refined_command_expression(c2).signature
                && unify_expr_slices(
                    &refined_command_expr_args(c1),
                    &refined_command_expr_args(c2),
                    pattern_vars,
                    bindings,
                    ctx,
                )
        }
        (
            TypeExpression::Builtin { chain: a, .. },
            TypeExpression::Builtin { chain: b, .. },
        ) => format_chain(a) == format_chain(b),
        (
            TypeExpression::Parameter { name: a, .. },
            TypeExpression::Parameter { name: b, .. },
        ) => a == b,
        _ => false,
    }
}

fn key_for_type_expression_simple(ty: &TypeExpression) -> String {
    match ty {
        TypeExpression::Builtin { chain, .. } => format!("\\\\{}", format_chain(chain)),
        TypeExpression::Parameter { name, .. } => name.clone(),
        TypeExpression::Command(cmd) => key_for_expression(&Expression {
            span: cmd.span,
            kind: ExpressionKind::Command(cmd.clone()),
        }),
        TypeExpression::RefinedCommand(cmd) => {
            let mut out = String::from("\\");
            if let Some(prefix) = &cmd.prefix_chain {
                out.push_str(&format_chain(prefix));
                out.push_str("::");
            }
            out.push_str(&shape_for_refined_command_expression(cmd).signature[1..]);
            out
        }
        _ => format!("{ty:?}"),
    }
}

pub(super) fn unify_prop_facts(
    pattern: &PropFact,
    target: &PropFact,
    pattern_vars: &HashSet<String>,
    initial: &HashMap<String, String>,
    ctx: &TypeContext,
) -> Vec<HashMap<String, String>> {
    match (pattern, target) {
        (PropFact::Type(p), PropFact::Type(t)) => {
            let mut bindings = initial.clone();
            if unify_type_facts(p, t, pattern_vars, &mut bindings, ctx) {
                vec![bindings]
            } else {
                Vec::new()
            }
        }
        (
            PropFact::Eq {
                left: l1,
                right: r1,
            },
            PropFact::Eq {
                left: l2,
                right: r2,
            },
        )
        | (
            PropFact::Neq {
                left: l1,
                right: r1,
            },
            PropFact::Neq {
                left: l2,
                right: r2,
            },
        ) => {
            let mut out = Vec::new();
            let mut b1 = initial.clone();
            if unify_keys(l1, l2, pattern_vars, &mut b1, ctx)
                && unify_keys(r1, r2, pattern_vars, &mut b1, ctx)
            {
                out.push(b1);
            }
            let mut b2 = initial.clone();
            if unify_keys(l1, r2, pattern_vars, &mut b2, ctx)
                && unify_keys(r1, l2, pattern_vars, &mut b2, ctx)
                && !out.contains(&b2)
            {
                out.push(b2);
            }
            out
        }
        (PropFact::Not(p), PropFact::Not(t)) => {
            unify_prop_facts(p, t, pattern_vars, initial, ctx)
        }
        (PropFact::Atom(a1), PropFact::Atom(a2)) => {
            let mut bindings = initial.clone();
            if unify_atom_facts(a1, a2, pattern_vars, &mut bindings, ctx) {
                vec![bindings]
            } else {
                Vec::new()
            }
        }
        (PropFact::AllOf(ps), PropFact::AllOf(ts))
        | (PropFact::AnyOf(ps), PropFact::AnyOf(ts))
        | (PropFact::OneOf(ps), PropFact::OneOf(ts)) => {
            unify_prop_slices(ps, ts, pattern_vars, initial, ctx)
        }
        (
            PropFact::If {
                premises: p1,
                conclusions: c1,
            },
            PropFact::If {
                premises: p2,
                conclusions: c2,
            },
        ) => {
            let mut out = Vec::new();
            for mid in unify_prop_slices(p1, p2, pattern_vars, initial, ctx) {
                for fin in unify_prop_slices(c1, c2, pattern_vars, &mid, ctx) {
                    if !out.contains(&fin) {
                        out.push(fin);
                    }
                }
            }
            out
        }
        (
            PropFact::Iff {
                left: l1,
                right: r1,
            },
            PropFact::Iff {
                left: l2,
                right: r2,
            },
        ) => {
            let mut out = Vec::new();
            for mid in unify_prop_facts(l1, l2, pattern_vars, initial, ctx) {
                for fin in unify_prop_facts(r1, r2, pattern_vars, &mid, ctx) {
                    if !out.contains(&fin) {
                        out.push(fin);
                    }
                }
            }
            for mid in unify_prop_facts(l1, r2, pattern_vars, initial, ctx) {
                for fin in unify_prop_facts(r1, l2, pattern_vars, &mid, ctx) {
                    if !out.contains(&fin) {
                        out.push(fin);
                    }
                }
            }
            out
        }
        (
            PropFact::Quantified {
                kind: k1,
                arity: a1,
                binder_facts: bf1,
                conditions: cd1,
                body: bd1,
            },
            PropFact::Quantified {
                kind: k2,
                arity: a2,
                binder_facts: bf2,
                conditions: cd2,
                body: bd2,
            },
        ) if k1 == k2 && a1 == a2 => {
            let mut out = Vec::new();
            for b1 in unify_prop_slices(bf1, bf2, pattern_vars, initial, ctx) {
                for b2 in unify_prop_slices(cd1, cd2, pattern_vars, &b1, ctx) {
                    for b3 in unify_prop_slices(bd1, bd2, pattern_vars, &b2, ctx) {
                        if !out.contains(&b3) {
                            out.push(b3);
                        }
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

fn unify_prop_slices(
    ps: &[PropFact],
    ts: &[PropFact],
    pattern_vars: &HashSet<String>,
    initial: &HashMap<String, String>,
    ctx: &TypeContext,
) -> Vec<HashMap<String, String>> {
    if ps.len() != ts.len() {
        return Vec::new();
    }
    let mut current = vec![initial.clone()];
    for (p, t) in ps.iter().zip(ts) {
        let mut next = Vec::new();
        for b in &current {
            for res in unify_prop_facts(p, t, pattern_vars, b, ctx) {
                if !next.contains(&res) {
                    next.push(res);
                }
            }
        }
        if next.is_empty() {
            return Vec::new();
        }
        current = next;
    }
    current
}

fn unify_type_facts(
    pat: &TypeFact,
    tgt: &TypeFact,
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    match (pat, tgt) {
        (
            TypeFact::Is {
                subject: s1,
                ty: t1,
                signature: sig1,
            },
            TypeFact::Is {
                subject: s2,
                ty: t2,
                signature: sig2,
            },
        ) => {
            if is_bare_ident(t1) && pattern_vars.contains(t1) {
                unify_keys(s1, s2, pattern_vars, bindings, ctx)
                    && unify_keys(t1, t2, pattern_vars, bindings, ctx)
            } else {
                sig1 == sig2
                    && unify_keys(s1, s2, pattern_vars, bindings, ctx)
                    && unify_keys(t1, t2, pattern_vars, bindings, ctx)
            }
        }
        (
            TypeFact::Is {
                subject: s1,
                ty: t1,
                ..
            },
            TypeFact::RefinedIs {
                subject: s2,
                ty: t2,
                ..
            },
        ) if is_bare_ident(t1) && pattern_vars.contains(t1) => {
            unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(t1, t2, pattern_vars, bindings, ctx)
        }
        (
            TypeFact::RefinedIs {
                subject: s1,
                ty: t1,
                signature: sig1,
                ..
            },
            TypeFact::RefinedIs {
                subject: s2,
                ty: t2,
                signature: sig2,
                ..
            },
        ) => {
            sig1 == sig2
                && unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(t1, t2, pattern_vars, bindings, ctx)
        }
        (
            TypeFact::Spec {
                subject: s1,
                operator: o1,
                target: t1,
            },
            TypeFact::Spec {
                subject: s2,
                operator: o2,
                target: t2,
            },
        ) => {
            o1 == o2
                && unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(t1, t2, pattern_vars, bindings, ctx)
        }
        (
            TypeFact::Spec {
                subject: s1,
                operator,
                target: t1,
            },
            TypeFact::MemberOf {
                subject: s2,
                collection: t2,
            },
        )
        | (
            TypeFact::MemberOf {
                subject: s1,
                collection: t1,
            },
            TypeFact::Spec {
                subject: s2,
                operator,
                target: t2,
            },
        ) if operator == "in" => {
            unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(t1, t2, pattern_vars, bindings, ctx)
        }
        (
            TypeFact::MemberOf {
                subject: s1,
                collection: c1,
            },
            TypeFact::MemberOf {
                subject: s2,
                collection: c2,
            },
        ) => {
            unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(c1, c2, pattern_vars, bindings, ctx)
        }
        (
            TypeFact::InfixSpec {
                subject: s1,
                signature: sig1,
                args: a1,
                target: t1,
            },
            TypeFact::InfixSpec {
                subject: s2,
                signature: sig2,
                args: a2,
                target: t2,
            },
        ) => {
            sig1 == sig2
                && a1.len() == a2.len()
                && unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(t1, t2, pattern_vars, bindings, ctx)
                && a1
                    .iter()
                    .zip(a2)
                    .all(|(x, y)| unify_keys(x, y, pattern_vars, bindings, ctx))
        }
        _ => false,
    }
}

fn unify_atom_facts(
    pat: &AtomFact,
    tgt: &AtomFact,
    pattern_vars: &HashSet<String>,
    bindings: &mut HashMap<String, String>,
    ctx: &TypeContext,
) -> bool {
    match (pat, tgt) {
        (
            AtomFact::Binary {
                operator: o1,
                left: l1,
                right: r1,
            },
            AtomFact::Binary {
                operator: o2,
                left: l2,
                right: r2,
            },
        ) => {
            o1 == o2
                && unify_keys(l1, l2, pattern_vars, bindings, ctx)
                && unify_keys(r1, r2, pattern_vars, bindings, ctx)
        }
        (
            AtomFact::Command {
                signature: s1,
                args: a1,
            },
            AtomFact::Command {
                signature: s2,
                args: a2,
            },
        )
        | (
            AtomFact::InfixCommand {
                signature: s1,
                args: a1,
            },
            AtomFact::InfixCommand {
                signature: s2,
                args: a2,
            },
        ) => {
            s1 == s2
                && a1.len() == a2.len()
                && a1
                    .iter()
                    .zip(a2)
                    .all(|(x, y)| unify_keys(x, y, pattern_vars, bindings, ctx))
        }
        (
            AtomFact::FreshFor {
                symbol: s1,
                target: t1,
            },
            AtomFact::FreshFor {
                symbol: s2,
                target: t2,
            },
        ) => {
            unify_keys(s1, s2, pattern_vars, bindings, ctx)
                && unify_keys(t1, t2, pattern_vars, bindings, ctx)
        }
        (AtomFact::Expr(e1), AtomFact::Expr(e2)) => {
            unify_keys(e1, e2, pattern_vars, bindings, ctx)
        }
        _ => false,
    }
}

// =============================================================================
// Rule extraction from Axiom: / Theorem:
// =============================================================================

pub(super) fn prop_fact_head_key(fact: &PropFact) -> String {
    match fact {
        PropFact::Type(tf) => match tf {
            TypeFact::Is { ty, signature, .. } => {
                if is_bare_ident(ty) {
                    "type:*".to_owned()
                } else {
                    format!("is:{signature}")
                }
            }
            TypeFact::RefinedIs { signature, .. } => format!("refined:{signature}"),
            TypeFact::Spec { operator, .. } => {
                if operator == "in" {
                    "member".to_owned()
                } else {
                    format!("spec:{operator}")
                }
            }
            TypeFact::MemberOf { .. } => "member".to_owned(),
            TypeFact::InfixSpec { signature, .. } => format!("infix:{signature}"),
            TypeFact::FunctionType { .. } => "fn".to_owned(),
        },
        PropFact::Eq { .. } => "eq".to_owned(),
        PropFact::Neq { .. } => "neq".to_owned(),
        PropFact::Not(inner) => format!("not:{}", prop_fact_head_key(inner)),
        PropFact::Atom(atom) => match atom {
            AtomFact::Binary { operator, .. } => format!("bin:{operator}"),
            AtomFact::Command { signature, .. } => format!("cmd:{signature}"),
            AtomFact::InfixCommand { signature, .. } => format!("icmd:{signature}"),
            AtomFact::FreshFor { .. } => "fresh".to_owned(),
            AtomFact::Expr(_) => "expr".to_owned(),
        },
        PropFact::AllOf(_) => "allOf".to_owned(),
        PropFact::AnyOf(_) => "anyOf".to_owned(),
        PropFact::OneOf(_) => "oneOf".to_owned(),
        PropFact::If { .. } => "if".to_owned(),
        PropFact::Iff { .. } => "iff".to_owned(),
        PropFact::Quantified { kind, .. } => format!("quant:{kind:?}"),
    }
}

pub(super) fn extract_rules_for_theorem(
    thm: &RegisteredTheorem,
    registry: &SignatureRegistry,
    skip_non_horn: bool,
) -> Vec<ExtractedRule> {
    let mut thm_ctx = TypeContext::default();
    thm_ctx.set_local_expression_aliases(thm.local_aliases.clone());

    let mut pattern_vars = HashSet::new();
    for p in &thm.heading_parameters {
        pattern_vars.insert(p.clone());
    }
    let mut given_order = Vec::new();
    let mut base_premises = Vec::new();

    for decl in &thm.given {
        for subject in declaration_subject_keys(decl) {
            if !given_order.contains(&subject) {
                given_order.push(subject.clone());
            }
            pattern_vars.insert(subject);
        }
        for tf in facts_from_declaration_statement_in_context(decl, &thm_ctx) {
            push_unique_prop(&mut base_premises, PropFact::Type(tf));
        }
        if decl.definition.is_some()
            && let Some(prop) = lower_clause_to_prop_fact(
                &Clause::Declaration(decl.clone()),
                &thm_ctx,
                registry,
            )
        {
            split_conjunction_into(prop, &mut base_premises);
        }
    }

    for clause in &thm.where_ {
        if let Some(prop) = lower_clause_to_prop_fact(clause, &thm_ctx, registry) {
            split_conjunction_into(prop, &mut base_premises);
        }
    }

    let mut rules = Vec::new();

    if thm.iff.is_empty() {
        for clause in &thm.then {
            peel_conclusion_clause(
                clause,
                thm,
                &thm_ctx,
                registry,
                &pattern_vars,
                &given_order,
                &base_premises,
                skip_non_horn,
                &mut rules,
            );
        }
    } else {
        // Top-level `then: L / iff: R`: emit both `L => R` and `R => L` directions!
        let mut lhs_props = Vec::new();
        for c in &thm.then {
            if let Some(p) = lower_clause_to_prop_fact(c, &thm_ctx, registry) {
                split_conjunction_into(p, &mut lhs_props);
            }
        }
        let mut rhs_props = Vec::new();
        for c in &thm.iff {
            if let Some(p) = lower_clause_to_prop_fact(c, &thm_ctx, registry) {
                split_conjunction_into(p, &mut rhs_props);
            }
        }

        let mut prem_lr = base_premises.clone();
        for p in &lhs_props {
            push_unique_prop(&mut prem_lr, p.clone());
        }
        for c in &thm.iff {
            peel_conclusion_clause(
                c,
                thm,
                &thm_ctx,
                registry,
                &pattern_vars,
                &given_order,
                &prem_lr,
                skip_non_horn,
                &mut rules,
            );
        }

        let mut prem_rl = base_premises.clone();
        for p in &rhs_props {
            push_unique_prop(&mut prem_rl, p.clone());
        }
        for c in &thm.then {
            peel_conclusion_clause(
                c,
                thm,
                &thm_ctx,
                registry,
                &pattern_vars,
                &given_order,
                &prem_rl,
                skip_non_horn,
                &mut rules,
            );
        }

        if !skip_non_horn && !lhs_props.is_empty() && !rhs_props.is_empty() {
            let iff_prop = PropFact::Iff {
                left: Box::new(conjunction(lhs_props)),
                right: Box::new(conjunction(rhs_props)),
            };
            push_rule(
                thm,
                &pattern_vars,
                &given_order,
                &base_premises,
                iff_prop,
                &mut rules,
            );
        }
    }

    rules
}

#[allow(clippy::too_many_arguments)]
fn peel_conclusion_clause(
    clause: &Clause,
    thm: &RegisteredTheorem,
    thm_ctx: &TypeContext,
    registry: &SignatureRegistry,
    vars: &HashSet<String>,
    given_order: &[String],
    premises: &[PropFact],
    skip_non_horn: bool,
    out: &mut Vec<ExtractedRule>,
) {
    match clause {
        Clause::AllOf(group) => {
            for c in &group.all_of.arguments {
                peel_conclusion_clause(
                    c,
                    thm,
                    thm_ctx,
                    registry,
                    vars,
                    given_order,
                    premises,
                    skip_non_horn,
                    out,
                );
            }
            if !skip_non_horn
                && let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry)
            {
                push_rule(thm, vars, given_order, premises, prop, out);
            }
        }
        Clause::ForAll(group) => {
            if !skip_non_horn
                && let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry)
            {
                push_rule(thm, vars, given_order, premises, prop, out);
            }
            let mut next_vars = vars.clone();
            let mut next_prems = premises.to_vec();
            for item in &group.for_all.arguments {
                let BindingOrSpec::Declaration(decl) = item;
                for s in declaration_subject_keys(decl) {
                    next_vars.insert(s);
                }
                for tf in facts_from_declaration_statement_in_context(decl, thm_ctx) {
                    push_unique_prop(&mut next_prems, PropFact::Type(tf));
                }
            }
            if let Some(where_) = &group.where_ {
                for c in &where_.arguments {
                    if let Some(p) = lower_clause_to_prop_fact(c, thm_ctx, registry) {
                        split_conjunction_into(p, &mut next_prems);
                    }
                }
            }
            for c in &group.then.arguments {
                peel_conclusion_clause(
                    c,
                    thm,
                    thm_ctx,
                    registry,
                    &next_vars,
                    given_order,
                    &next_prems,
                    skip_non_horn,
                    out,
                );
            }
        }
        Clause::ForArbitrary(group) => {
            if !skip_non_horn
                && let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry)
            {
                push_rule(thm, vars, given_order, premises, prop, out);
            }
            let mut next_vars = vars.clone();
            let mut next_prems = premises.to_vec();
            for item in &group.for_arbitrary.arguments {
                let BindingOrSpec::Declaration(decl) = item;
                for s in declaration_subject_keys(decl) {
                    next_vars.insert(s);
                }
                for tf in facts_from_declaration_statement_in_context(decl, thm_ctx) {
                    push_unique_prop(&mut next_prems, PropFact::Type(tf));
                }
            }
            if let Some(where_) = &group.where_ {
                for c in &where_.arguments {
                    if let Some(p) = lower_clause_to_prop_fact(c, thm_ctx, registry) {
                        split_conjunction_into(p, &mut next_prems);
                    }
                }
            }
            for c in &group.then.arguments {
                peel_conclusion_clause(
                    c,
                    thm,
                    thm_ctx,
                    registry,
                    &next_vars,
                    given_order,
                    &next_prems,
                    skip_non_horn,
                    out,
                );
            }
        }
        Clause::If(group) => {
            if !skip_non_horn
                && let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry)
            {
                push_rule(thm, vars, given_order, premises, prop, out);
            }
            let mut next_prems = premises.to_vec();
            for c in &group.if_.arguments {
                if let Some(p) = lower_clause_to_prop_fact(c, thm_ctx, registry) {
                    split_conjunction_into(p, &mut next_prems);
                }
            }
            for c in &group.then.arguments {
                peel_conclusion_clause(
                    c,
                    thm,
                    thm_ctx,
                    registry,
                    vars,
                    given_order,
                    &next_prems,
                    skip_non_horn,
                    out,
                );
            }
        }
        Clause::Iff(group) => {
            if !skip_non_horn
                && let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry)
            {
                push_rule(thm, vars, given_order, premises, prop, out);
            }
            let mut lhs = premises.to_vec();
            for c in &group.then.arguments {
                if let Some(p) = lower_clause_to_prop_fact(c, thm_ctx, registry) {
                    split_conjunction_into(p, &mut lhs);
                }
            }
            for c in &group.iff.arguments {
                peel_conclusion_clause(
                    c,
                    thm,
                    thm_ctx,
                    registry,
                    vars,
                    given_order,
                    &lhs,
                    skip_non_horn,
                    out,
                );
            }
            let mut rhs = premises.to_vec();
            for c in &group.iff.arguments {
                if let Some(p) = lower_clause_to_prop_fact(c, thm_ctx, registry) {
                    split_conjunction_into(p, &mut rhs);
                }
            }
            for c in &group.then.arguments {
                peel_conclusion_clause(
                    c,
                    thm,
                    thm_ctx,
                    registry,
                    vars,
                    given_order,
                    &rhs,
                    skip_non_horn,
                    out,
                );
            }
        }
        Clause::Equivalently(group) => {
            let args = &group.equivalently.arguments;
            for (i, prem_clause) in args.iter().enumerate() {
                let mut next_prems = premises.to_vec();
                if let Some(p) = lower_clause_to_prop_fact(prem_clause, thm_ctx, registry) {
                    split_conjunction_into(p, &mut next_prems);
                }
                for (j, concl_clause) in args.iter().enumerate() {
                    if i == j {
                        continue;
                    }
                    peel_conclusion_clause(
                        concl_clause,
                        thm,
                        thm_ctx,
                        registry,
                        vars,
                        given_order,
                        &next_prems,
                        skip_non_horn,
                        out,
                    );
                }
            }
        }
        Clause::Exists(_) | Clause::ExistsUnique(_) | Clause::AnyOf(_) | Clause::OneOf(_) => {
            if !skip_non_horn
                && let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry)
            {
                push_rule(thm, vars, given_order, premises, prop, out);
            }
        }
        _ => {
            if let Some(prop) = lower_clause_to_prop_fact(clause, thm_ctx, registry) {
                match prop {
                    PropFact::AllOf(items) => {
                        for item in items {
                            push_rule(thm, vars, given_order, premises, item, out);
                        }
                    }
                    other => {
                        if skip_non_horn
                            && matches!(
                                &other,
                                PropFact::AnyOf(_)
                                    | PropFact::OneOf(_)
                                    | PropFact::Quantified {
                                        kind: QuantifierKind::Exists
                                            | QuantifierKind::ExistsUnique,
                                        ..
                                    }
                            )
                        {
                            return;
                        }
                        push_rule(thm, vars, given_order, premises, other, out);
                    }
                }
            }
        }
    }
}

fn push_rule(
    thm: &RegisteredTheorem,
    vars: &HashSet<String>,
    _given_order: &[String],
    premises: &[PropFact],
    conclusion: PropFact,
    out: &mut Vec<ExtractedRule>,
) {
    let head_key = prop_fact_head_key(&conclusion);
    out.push(ExtractedRule {
        theorem_signature: thm.signature.clone(),
        kind: thm.kind,
        order_index: thm.order_index,
        pattern_vars: vars.clone(),
        premises: premises.to_vec(),
        conclusion,
        head_key,
    });
}

fn push_unique_prop(list: &mut Vec<PropFact>, prop: PropFact) {
    if !list.contains(&prop) {
        list.push(prop);
    }
}

fn split_conjunction_into(prop: PropFact, out: &mut Vec<PropFact>) {
    match prop {
        PropFact::AllOf(items) => {
            for item in items {
                split_conjunction_into(item, out);
            }
        }
        other => push_unique_prop(out, other),
    }
}

// =============================================================================
// Single-step & structured justification verification (`mlg check`)
// =============================================================================

/// Assumes a verified (or `unverified:`-accepted) clause into `context` so both
/// `TypeFact` and generalized `PropFact`/EUF queries see it.
pub(super) fn assume_verified_clause(
    clause: &Clause,
    context: &mut TypeContext,
    registry: &SignatureRegistry,
) {
    collect_clause_assumptions(clause, context);
    context.assume_clause_props(clause, registry);
}

/// Verifies a top-level `JustificationEntry` and assumes its `have:` fact into `context`.
pub(super) fn verify_and_assume_justification_entry(
    entry: &JustificationEntry,
    context: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    verify_justification_statement(&entry.have, &entry.proof, context, path, locator, registry, event_log);
    assume_verified_clause(&entry.have, context, registry);
}

/// Verifies a single `have:` / `notice:` / `thus:` statement against its `<proof-body>`.
fn verify_justification_statement(
    statement: &Clause,
    proof: &JustificationProofBody,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    // Statements in justifications must be predicates/propositions (not variable declarations).
    reject_specification_clauses(std::slice::from_ref(statement), path, locator, event_log);
    check_clause(statement, context, path, locator, registry, event_log);

    let Some(goal_prop) = lower_clause_to_prop_fact(statement, context, registry) else {
        emit_error(
            event_log,
            path,
            None,
            "Justification statement could not be lowered to a verifiable proposition",
        );
        return;
    };

    match proof {
        JustificationProofBody::Unverified { reason } => {
            let goal_desc = render_prop_fact(&goal_prop);
            let suffix = match reason {
                Some(note) if !note.0.trim().is_empty() => format!(" ({})", note.0.trim()),
                _ => String::new(),
            };
            emit_warning(
                event_log,
                path,
                locator.locate_symbol("unverified"),
                format!("Unverified justification for `{goal_desc}`{suffix}"),
            );
        }
        JustificationProofBody::By { by, because } => {
            let mut local_ctx = context.clone();
            if let Some(because) = because {
                for sub in &because.arguments {
                    verify_sub_proof_and_export(
                        sub,
                        context,
                        &mut local_ctx,
                        path,
                        locator,
                        registry,
                        event_log,
                    );
                }
            }
            verify_by_citation(
                &goal_prop,
                statement,
                by,
                &local_ctx,
                path,
                locator,
                registry,
                event_log,
            );
        }
        JustificationProofBody::Because(because) => {
            let mut local_ctx = context.clone();
            for sub in &because.arguments {
                verify_sub_proof_and_export(
                    sub,
                    context,
                    &mut local_ctx,
                    path,
                    locator,
                    registry,
                    event_log,
                );
            }
            if !local_ctx.prove_prop_fact(&goal_prop, registry) {
                emit_error(
                    event_log,
                    path,
                    None,
                    format!(
                        "Could not establish `{}` from the `because:` sub-proofs",
                        render_prop_fact(&goal_prop)
                    ),
                );
            }
        }
    }
}

/// Verifies one `. have:` or `. notice: ... thus: ...` sub-proof under `outer_ctx`
/// and exports its conclusion into `export_ctx`.
fn verify_sub_proof_and_export(
    sub: &JustificationSubProof,
    outer_ctx: &TypeContext,
    export_ctx: &mut TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    match sub {
        JustificationSubProof::Have { have, proof } => {
            verify_justification_statement(
                have,
                proof,
                outer_ctx,
                path,
                locator,
                registry,
                event_log,
            );
            assume_verified_clause(have, export_ctx, registry);
        }
        JustificationSubProof::ForwardChain(steps) => {
            let mut chain_ctx = outer_ctx.clone();
            for step in steps {
                let step_ctx = match step.kind {
                    // `notice:` observes a fact from the enclosing scope (fresh thread).
                    JustificationForwardKind::Notice => outer_ctx,
                    // `thus:` deduces from enclosing scope + all prior steps in this chain.
                    JustificationForwardKind::Thus => &chain_ctx,
                };
                verify_justification_statement(
                    &step.statement,
                    &step.proof,
                    step_ctx,
                    path,
                    locator,
                    registry,
                    event_log,
                );
                assume_verified_clause(&step.statement, &mut chain_ctx, registry);
            }
            if let Some(last) = steps.last() {
                assume_verified_clause(&last.statement, export_ctx, registry);
            }
        }
    }
}

fn context_with_clause_expression_results(
    clause: &Clause,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> TypeContext {
    let mut ctx = context.clone();
    fn collect_exprs<'a>(expr: &'a Expression, out: &mut Vec<&'a Expression>) {
        let expr = unwrap_expr(expr);
        out.push(expr);
        match &expr.kind {
            ExpressionKind::Binary { left, right, .. } => {
                collect_exprs(left, out);
                collect_exprs(right, out);
            }
            ExpressionKind::InfixCommand { left, right, .. } => {
                collect_exprs(left, out);
                collect_exprs(right, out);
            }
            ExpressionKind::Prefix { expression, .. }
            | ExpressionKind::Postfix { expression, .. } => {
                collect_exprs(expression, out);
            }
            ExpressionKind::FunctionCall { arguments, .. } => {
                for a in arguments {
                    collect_exprs(a, out);
                }
            }
            ExpressionKind::Command(cmd) => {
                for a in command_expression_arguments(cmd) {
                    collect_exprs(a, out);
                }
            }
            _ => {}
        }
    }
    if let Clause::Expression(expr) = clause {
        let mut exprs = Vec::new();
        collect_exprs(expr, &mut exprs);
        // Bottom-up order so sub-expressions are enriched before enclosing ones.
        for e in exprs.into_iter().rev() {
            ctx = context_with_expression_result_facts(e, &ctx, registry);
        }
    }
    ctx
}

#[allow(clippy::too_many_arguments)]
fn verify_by_citation(
    goal_prop: &PropFact,
    goal_clause: &Clause,
    by: &JustificationBySection,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let enriched_ctx = context_with_clause_expression_results(goal_clause, context, registry);
    let context = &enriched_ctx;
    match &by.citation {
        JustificationCitation::Label(label) => {
            let key = label.to_string();
            let Some(labeled_fact) = context.labeled_fact(&key) else {
                emit_error(
                    event_log,
                    path,
                    None,
                    format!(
                        "Label `(:{key}:)` cited in `by:` is not an in-scope labeled fact"
                    ),
                );
                return;
            };
            let mut single_ctx = TypeContext::default();
            single_ctx.euf = context.euf.clone();
            single_ctx.assume_prop_fact(labeled_fact.clone());
            // Check direct entailment from the cited label (using EUF + local typing/subtyping).
            if !single_ctx.prove_prop_fact(goal_prop, registry)
                && !context.prove_prop_fact(goal_prop, registry)
            {
                emit_error(
                    event_log,
                    path,
                    None,
                    format!(
                        "Could not establish `{}` directly by `(:{key}:)` (which states `{}`)",
                        render_prop_fact(goal_prop),
                        render_prop_fact(labeled_fact)
                    ),
                );
            }
        }
        JustificationCitation::Expression(expression) => {
            verify_by_theorem_expression(
                goal_prop,
                expression,
                context,
                path,
                locator,
                registry,
                event_log,
            );
        }
    }
}

fn verify_by_theorem_expression(
    goal_prop: &PropFact,
    expression: &Expression,
    context: &TypeContext,
    path: &Path,
    locator: &mut SourceLocator<'_>,
    registry: &SignatureRegistry,
    event_log: &mut EventLog,
) {
    let expr = unwrap_expr(expression);
    let ExpressionKind::Command(command) = &expr.kind else {
        emit_error(
            event_log,
            path,
            None,
            "Justification `by:` must cite an `Axiom`, `Theorem`, or local `(:label:)`",
        );
        return;
    };

    // Check any argument expressions or `#given{...}` values passed in `by:`.
    for arg in command_expr_all_args(command) {
        check_expression(arg, context, path, locator, registry, event_log);
    }
    if let Some(cmd_ctx) = &command.context {
        for arg in &cmd_ctx.arguments {
            match arg {
                CommandContextArgument::Assignment { value, .. }
                | CommandContextArgument::Expression(value) => {
                    check_expression(value, context, path, locator, registry, event_log);
                }
                _ => {}
            }
        }
    }

    let shape = shape_for_command_expression(command);
    let position = locator.locate_reference(&shape);
    let resolved = resolve_definition_signature(&shape, registry).ok().flatten();
    let Some(signature) = resolved else {
        // Unknown command reference is already reported by pass 2 reference validation.
        return;
    };
    let Some(entry) = registry.definitions.get(signature) else {
        return;
    };

    match entry.kind {
        DefinitionKind::Conjecture => {
            emit_error(
                event_log,
                path,
                position,
                format!("Conjecture `{signature}` cannot be used as a justification"),
            );
            return;
        }
        DefinitionKind::Axiom | DefinitionKind::Theorem => {}
        other => {
            emit_error(
                event_log,
                path,
                position,
                format!(
                    "Justification `by:` must cite an `Axiom` or `Theorem`, but `{signature}` is a `{}`",
                    other.label()
                ),
            );
            return;
        }
    }

    // Reject self-justification.
    if context
        .current_item_signature
        .as_deref()
        .is_some_and(|cur| cur == signature)
    {
        emit_error(
            event_log,
            path,
            position,
            format!("Item `{signature}` cannot justify itself"),
        );
        return;
    }

    // Reject cyclic justification chains across theorems/axioms.
    if let Some(cur) = context.current_item_signature.as_deref()
        && let Some(cycle_path) = registry.justification_cycles.get(cur)
        && cycle_path.contains(signature)
    {
        emit_error(
            event_log,
            path,
            position,
            format!("Cyclic justification dependency involving `{cur}` ({cycle_path})"),
        );
        return;
    }

    let Some(thm) = registry.theorem_items.get(signature) else {
        return;
    };

    let rules = extract_rules_for_theorem(thm, registry, false);
    if rules.is_empty() {
        emit_error(
            event_log,
            path,
            position,
            format!("Could not extract a verifiable conclusion from `{signature}`"),
        );
        return;
    }

    // Gather explicit bindings from heading arguments and `#given{...}` / `#using{...}`.
    let mut explicit_bindings = HashMap::new();
    let heading_actuals: Vec<String> = command_expr_all_args(command)
        .into_iter()
        .map(|arg| effective_key_for_expression(arg, context, registry))
        .collect();
    for (param, actual) in thm.heading_parameters.iter().zip(heading_actuals) {
        explicit_bindings.insert(param.clone(), actual);
    }
    if let Some(cmd_ctx) = &command.context {
        let given_names: Vec<String> = thm
            .given
            .iter()
            .flat_map(declaration_subject_keys)
            .collect();
        let mut positional_index = 0usize;
        for arg in &cmd_ctx.arguments {
            match arg {
                CommandContextArgument::Assignment { name, value, .. } => {
                    let val = effective_key_for_expression(value, context, registry);
                    explicit_bindings.insert(name.clone(), val);
                }
                CommandContextArgument::Expression(value) => {
                    if let Some(name) = given_names.get(positional_index) {
                        let val = effective_key_for_expression(value, context, registry);
                        explicit_bindings.insert(name.clone(), val);
                    }
                    positional_index += 1;
                }
                _ => {}
            }
        }
    }

    let mut matched_any_conclusion = false;
    let mut best_missing: Option<Vec<String>> = None;

    for rule in &rules {
        let unifiers = unify_prop_facts(
            &rule.conclusion,
            goal_prop,
            &rule.pattern_vars,
            &explicit_bindings,
            context,
        );
        for unifier in unifiers {
            matched_any_conclusion = true;
            match verify_rule_premises_with_unifier(rule, &unifier, context, registry) {
                Ok(()) => return,
                Err(missing) => {
                    if best_missing
                        .as_ref()
                        .is_none_or(|prev| missing.len() < prev.len())
                    {
                        best_missing = Some(missing);
                    }
                }
            }
        }
    }

    if !matched_any_conclusion {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Conclusion of `{signature}` does not match `{}`",
                render_prop_fact(goal_prop)
            ),
        );
    } else if let Some(missing) = best_missing {
        emit_error(
            event_log,
            path,
            position,
            format!(
                "Could not verify premises of `{signature}` for `{}`: unsatisfied premise(s): {}",
                render_prop_fact(goal_prop),
                missing
                    .into_iter()
                    .map(|m| format!("`{m}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
}

/// Checks all premises of `rule` under `unifier`, locally solving any premise-only
/// unbound pattern variables (such as the middle set `B` in transitivity) from
/// facts already in `context`.
fn verify_rule_premises_with_unifier(
    rule: &ExtractedRule,
    unifier: &HashMap<String, String>,
    context: &TypeContext,
    registry: &SignatureRegistry,
) -> Result<(), Vec<String>> {
    let unbound: Vec<String> = rule
        .pattern_vars
        .iter()
        .filter(|v| {
            !unifier.contains_key(*v)
                && rule.premises.iter().any(|p| prop_fact_mentions(p, v))
        })
        .cloned()
        .collect();

    if unbound.is_empty() {
        let mut missing = Vec::new();
        for premise in &rule.premises {
            let inst = substitute_prop_fact(premise, unifier);
            if !context.prove_prop_fact(&inst, registry) {
                missing.push(render_prop_fact(&inst));
            }
        }
        return if missing.is_empty() {
            Ok(())
        } else {
            Err(missing)
        };
    }

    let known = collect_context_positive_facts(context);
    let mut best_missing: Option<Vec<String>> = None;
    let mut candidates = Vec::new();
    collect_premise_var_completions(
        &rule.premises,
        &rule.pattern_vars,
        &unbound,
        unifier,
        &known,
        context,
        &mut candidates,
        32,
    );

    for full_bindings in candidates {
        let mut missing = Vec::new();
        for premise in &rule.premises {
            let inst = substitute_prop_fact(premise, &full_bindings);
            if !context.prove_prop_fact(&inst, registry) {
                missing.push(render_prop_fact(&inst));
            }
        }
        if missing.is_empty() {
            return Ok(());
        }
        if best_missing
            .as_ref()
            .is_none_or(|prev| missing.len() < prev.len())
        {
            best_missing = Some(missing);
        }
    }

    Err(best_missing.unwrap_or_else(|| {
        rule.premises
            .iter()
            .map(|p| render_prop_fact(&substitute_prop_fact(p, unifier)))
            .collect()
    }))
}

#[allow(clippy::too_many_arguments)]
fn collect_premise_var_completions(
    premises: &[PropFact],
    pattern_vars: &HashSet<String>,
    remaining_unbound: &[String],
    current: &HashMap<String, String>,
    known_facts: &[PropFact],
    ctx: &TypeContext,
    out: &mut Vec<HashMap<String, String>>,
    limit: usize,
) {
    if out.len() >= limit {
        return;
    }
    let next_unbound: Vec<String> = remaining_unbound
        .iter()
        .filter(|v| !current.contains_key(*v))
        .cloned()
        .collect();
    if next_unbound.is_empty() {
        if !out.contains(current) {
            out.push(current.clone());
        }
        return;
    }

    // Collect candidate premises that mention at least one unbound variable,
    // preferring relational/non-generic premises (`\:subset?:/`, `=`, binary ops)
    // over bare `v is? \set` typing premises (since defined constants like `\rationals`
    // are proved via `registry.type_infos` rather than appearing as local `Is` facts).
    let mut matching_premises: Vec<&PropFact> = premises
        .iter()
        .filter(|p| next_unbound.iter().any(|v| prop_fact_mentions(p, v)))
        .collect();
    if matching_premises.is_empty() {
        if !out.contains(current) {
            out.push(current.clone());
        }
        return;
    }
    matching_premises.sort_by_key(|p| {
        let unbound_count = next_unbound
            .iter()
            .filter(|v| prop_fact_mentions(p, v))
            .count();
        let is_generic_type = matches!(p, PropFact::Type(TypeFact::Is { .. }));
        (is_generic_type, unbound_count)
    });

    let mut matched_any = false;
    for premise in matching_premises {
        let inst_premise = substitute_prop_fact(premise, current);
        for fact in known_facts {
            for next_bindings in unify_prop_facts(&inst_premise, fact, pattern_vars, current, ctx) {
                if next_bindings.len() > current.len() {
                    matched_any = true;
                    collect_premise_var_completions(
                        premises,
                        pattern_vars,
                        &next_unbound,
                        &next_bindings,
                        known_facts,
                        ctx,
                        out,
                        limit,
                    );
                    if out.len() >= limit {
                        return;
                    }
                }
            }
        }
    }

    // Also allow leaving remaining vars uninstantiated if no fact matched (so error reporting works).
    if !matched_any && !out.contains(current) {
        out.push(current.clone());
    }
}

fn collect_context_positive_facts(context: &TypeContext) -> Vec<PropFact> {
    let mut facts: Vec<PropFact> = context.prop_facts.facts().to_vec();
    for tf in context.facts_slice() {
        let pf = PropFact::Type(tf.clone());
        if !facts.contains(&pf) {
            facts.push(pf);
        }
    }
    facts
}

// =============================================================================
// Offline `mlg justify` rule index & iterative-deepening search
// =============================================================================

pub(crate) struct RuleIndex {
    by_head: HashMap<String, Vec<ExtractedRule>>,
    wildcards: Vec<ExtractedRule>,
}

impl RuleIndex {
    pub(crate) fn build(registry: &SignatureRegistry) -> Self {
        let mut by_head: HashMap<String, Vec<ExtractedRule>> = HashMap::new();
        let mut wildcards = Vec::new();
        let mut theorems: Vec<&RegisteredTheorem> = registry.theorem_items.values().collect();
        theorems.sort_by(|a, b| {
            a.order_index
                .cmp(&b.order_index)
                .then_with(|| a.signature.cmp(&b.signature))
        });

        for thm in theorems {
            for rule in extract_rules_for_theorem(thm, registry, true) {
                if rule.head_key == "type:*" || rule.head_key == "expr" {
                    wildcards.push(rule);
                } else {
                    by_head.entry(rule.head_key.clone()).or_default().push(rule);
                }
            }
        }

        Self { by_head, wildcards }
    }

    fn candidates<'a>(&'a self, head_key: &str) -> impl Iterator<Item = &'a ExtractedRule> {
        let exact = self
            .by_head
            .get(head_key)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        exact.iter().chain(self.wildcards.iter())
    }
}

/// Runs iterative-deepening backward search (`1 ..= max_depth`) for one failed obligation.
pub(crate) fn search_obligation(
    obligation: &FailedObligation,
    index: &RuleIndex,
    registry: &SignatureRegistry,
    max_depth: usize,
) -> Option<ProofTree> {
    if obligation
        .context
        .prove_prop_fact(&obligation.goal_prop, registry)
    {
        return Some(ProofTree::InScope);
    }

    let forbidden: HashSet<String> = obligation
        .item_signature
        .as_deref()
        .map(|sig| transitive_dependents_of(sig, registry))
        .unwrap_or_default();

    let known = collect_context_positive_facts(&obligation.context);

    for depth in 1..=max_depth {
        let mut nodes_left = MAX_SEARCH_NODES;
        let mut active_goals = Vec::new();
        let solutions = search_at_depth(
            &obligation.goal_prop,
            depth,
            &obligation.context,
            &known,
            &forbidden,
            index,
            registry,
            &mut active_goals,
            &mut nodes_left,
        );
        if let Some((best_tree, _)) = solutions.into_iter().min_by(|a, b| a.1.cmp(&b.1)) {
            return Some(best_tree);
        }
    }

    None
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ProofRank {
    depth: usize,
    total_steps: usize,
    /// `0` for `Axiom`, `1` for `Theorem` (prefers axioms over theorems).
    theorem_weight: usize,
    /// Sum of `toc` order indices (prefers `toc`-earlier theorems without requiring linear order).
    order_sum: usize,
    /// Tie-breaker by lexicographical theorem signature.
    first_signature: String,
}

#[allow(clippy::too_many_arguments)]
fn search_at_depth(
    goal: &PropFact,
    remaining_depth: usize,
    ctx: &TypeContext,
    known_facts: &[PropFact],
    forbidden: &HashSet<String>,
    index: &RuleIndex,
    registry: &SignatureRegistry,
    active_goals: &mut Vec<PropFact>,
    nodes_left: &mut usize,
) -> Vec<(ProofTree, ProofRank)> {
    if ctx.prove_prop_fact(goal, registry) {
        return vec![(
            ProofTree::InScope,
            ProofRank {
                depth: 0,
                total_steps: 0,
                theorem_weight: 0,
                order_sum: 0,
                first_signature: String::new(),
            },
        )];
    }

    if remaining_depth == 0 || *nodes_left == 0 {
        return Vec::new();
    }
    if active_goals.iter().any(|g| prop_facts_euf_equal(g, goal, &ctx.euf)) {
        return Vec::new();
    }

    *nodes_left = nodes_left.saturating_sub(1);
    active_goals.push(goal.clone());

    let head = prop_fact_head_key(goal);
    let empty_bindings = HashMap::new();
    let mut results = Vec::new();

    for rule in index.candidates(&head) {
        if *nodes_left == 0 {
            break;
        }
        if forbidden.contains(&rule.theorem_signature) {
            continue;
        }
        let unifiers = unify_prop_facts(
            &rule.conclusion,
            goal,
            &rule.pattern_vars,
            &empty_bindings,
            ctx,
        );
        for unifier in unifiers {
            let unbound: Vec<String> = rule
                .pattern_vars
                .iter()
                .filter(|v| {
                    !unifier.contains_key(*v)
                        && rule.premises.iter().any(|p| prop_fact_mentions(p, v))
                })
                .cloned()
                .collect();

            let candidate_bindings = if unbound.is_empty() {
                vec![unifier]
            } else {
                let mut completed = Vec::new();
                collect_premise_var_completions(
                    &rule.premises,
                    &rule.pattern_vars,
                    &unbound,
                    &unifier,
                    known_facts,
                    ctx,
                    &mut completed,
                    12,
                );
                // Keep only completions that bind every unbound premise variable.
                completed
                    .into_iter()
                    .filter(|b| unbound.iter().all(|v| b.contains_key(v)))
                    .collect()
            };

            for bindings in candidate_bindings {
                let mut child_trees = Vec::new();
                let mut child_theorem_weight = 0usize;
                let mut child_order_sum = 0usize;
                let mut all_ok = true;

                for premise in &rule.premises {
                    let inst = substitute_prop_fact(premise, &bindings);
                    if ctx.prove_prop_fact(&inst, registry) {
                        continue;
                    }
                    if remaining_depth == 1 {
                        all_ok = false;
                        break;
                    }
                    let sub_solutions = search_at_depth(
                        &inst,
                        remaining_depth - 1,
                        ctx,
                        known_facts,
                        forbidden,
                        index,
                        registry,
                        active_goals,
                        nodes_left,
                    );
                    if let Some((best_child, best_rank)) =
                        sub_solutions.into_iter().min_by(|a, b| a.1.cmp(&b.1))
                    {
                        child_theorem_weight += best_rank.theorem_weight;
                        child_order_sum += best_rank.order_sum;
                        child_trees.push(best_child);
                    } else {
                        all_ok = false;
                        break;
                    }
                }

                if all_ok {
                    // Check if any premise-only unbound vars need explicit `#given{...}`
                    // (usually local matching resolves them, so only emit if needed).
                    let tree = ProofTree::Step {
                        goal_text: render_prop_fact(goal),
                        theorem_signature: rule.theorem_signature.clone(),
                        explicit_given: Vec::new(),
                        children: child_trees,
                    };
                    let rank = ProofRank {
                        depth: tree.depth(),
                        total_steps: tree.total_steps(),
                        theorem_weight: child_theorem_weight
                            + usize::from(rule.kind != DefinitionKind::Axiom),
                        order_sum: child_order_sum + rule.order_index,
                        first_signature: rule.theorem_signature.clone(),
                    };
                    results.push((tree, rank));
                    // Cap collected alternatives per goal to keep search snappy.
                    if results.len() >= 8 {
                        break;
                    }
                }
            }
        }
    }

    active_goals.pop();
    results
}

// =============================================================================
// Rendering `PropFact` / `ProofTree` into canonical Stage 4 `.mlg` syntax
// =============================================================================

pub(super) fn render_type_fact_predicate(fact: &TypeFact) -> String {
    match fact {
        TypeFact::Is { subject, ty, .. } | TypeFact::RefinedIs { subject, ty, .. } => {
            format!("{subject} is? {ty}")
        }
        TypeFact::Spec {
            subject,
            operator,
            target,
        } => format!("{subject} \"{operator}\"? {target}"),
        TypeFact::MemberOf {
            subject,
            collection,
        } => format!("{subject} \"in\"? {collection}"),
        TypeFact::InfixSpec {
            subject,
            signature,
            args,
            target,
        } => {
            let base = signature.strip_suffix(":/").unwrap_or(signature);
            let rendered_args = if args.is_empty() {
                String::new()
            } else {
                format!("{{{}}}", args.join(", "))
            };
            format!("{subject} {base}{rendered_args}?:/ {target}")
        }
        TypeFact::FunctionType {
            subject,
            inputs,
            output,
            ..
        } => {
            let rendered_inputs = inputs
                .iter()
                .map(|s| match s {
                    FunctionTypeFactSpec::Is { ty, .. } => format!("_ is {ty}"),
                    FunctionTypeFactSpec::Spec { operator, target } => {
                        format!("_ \"{operator}\" {target}")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let rendered_output = match output {
                FunctionTypeFactSpec::Is { ty, .. } => format!("_ is {ty}"),
                FunctionTypeFactSpec::Spec { operator, target } => {
                    format!("_ \"{operator}\" {target}")
                }
            };
            format!("{subject} is? ({rendered_inputs}) -> ({rendered_output})")
        }
    }
}

pub(super) fn render_prop_fact(fact: &PropFact) -> String {
    match fact {
        PropFact::Type(tf) => render_type_fact_predicate(tf),
        PropFact::Eq { left, right } => format!("{left} = {right}"),
        PropFact::Neq { left, right } => format!("{left} != {right}"),
        PropFact::Not(inner) => format!("\\\\not{{{}}}", render_prop_fact(inner)),
        PropFact::AllOf(items) => format!(
            "\\\\allOf{{{}}}",
            items
                .iter()
                .map(render_prop_fact)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        PropFact::AnyOf(items) => format!(
            "\\\\anyOf{{{}}}",
            items
                .iter()
                .map(render_prop_fact)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        PropFact::OneOf(items) => format!(
            "\\\\oneOf{{{}}}",
            items
                .iter()
                .map(render_prop_fact)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        PropFact::If {
            premises,
            conclusions,
        } => format!(
            "\\\\if{{{}}}:then{{{}}}",
            premises
                .iter()
                .map(render_prop_fact)
                .collect::<Vec<_>>()
                .join("; "),
            conclusions
                .iter()
                .map(render_prop_fact)
                .collect::<Vec<_>>()
                .join("; ")
        ),
        PropFact::Iff { left, right } => {
            format!(
                "\\\\have{{{}}}:iff{{{}}}",
                render_prop_fact(left),
                render_prop_fact(right)
            )
        }
        PropFact::Quantified { .. } => "<quantified>".to_owned(),
        PropFact::Atom(atom) => match atom {
            AtomFact::Binary {
                operator,
                left,
                right,
            } => format!("{left} {operator} {right}"),
            AtomFact::Command { signature, args } => {
                if args.is_empty() {
                    signature.clone()
                } else {
                    format!("{signature}{{{}}}", args.join(", "))
                }
            }
            AtomFact::InfixCommand { signature, args } => {
                if args.len() == 2 {
                    format!("{} {signature} {}", args[0], args[1])
                } else {
                    format!("{signature}({})", args.join(", "))
                }
            }
            AtomFact::FreshFor { symbol, target } => {
                format!("\\\\fresh{{{symbol}}}:for{{{target}}}")
            }
            AtomFact::Expr(s) => s.clone(),
        },
    }
}

/// Formats a `ProofTree` into canonical Stage 4 `.mlg` lines (indented at `indent` spaces
/// for the leading `. have:`).
pub(crate) fn format_proof_tree_entry(
    tree: &ProofTree,
    for_label: Option<&str>,
    indent: usize,
) -> String {
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 2);
    let ProofTree::Step {
        goal_text,
        theorem_signature,
        explicit_given,
        children,
        ..
    } = tree
    else {
        return String::new();
    };

    let mut lines = Vec::new();
    lines.push(format!("{pad}. have: {goal_text}"));
    if let Some(label) = for_label {
        lines.push(format!("{inner}for: (:{label}:)"));
    }

    if children.is_empty() {
        lines.push(format!(
            "{inner}by: {}",
            format_citation(theorem_signature, explicit_given)
        ));
    } else if let Some(chain) = try_flatten_linear_chain(tree) {
        lines.push(format!("{inner}because:"));
        format_forward_chain(&chain, indent + 2, &mut lines);
    } else {
        lines.push(format!(
            "{inner}by: {}",
            format_citation(theorem_signature, explicit_given)
        ));
        lines.push(format!("{inner}because:"));
        for child in children {
            format_sub_proof(child, indent + 2, &mut lines);
        }
    }

    lines.join("\n")
}

fn format_citation(sig: &str, explicit_given: &[(String, String)]) -> String {
    if explicit_given.is_empty() {
        sig.to_owned()
    } else {
        let pairs: Vec<String> = explicit_given
            .iter()
            .map(|(k, v)| format!("{k} := {v}"))
            .collect();
        format!("{sig}#given{{{}}}", pairs.join("; "))
    }
}

/// If `tree` is a linear chain (`c -> b -> a`, each node having <= 1 child) of length >= 2,
/// returns the steps ordered bottom-up (`[c, b, a]`).
fn try_flatten_linear_chain(tree: &ProofTree) -> Option<Vec<&ProofTree>> {
    let mut rev = Vec::new();
    let mut cur = tree;
    loop {
        match cur {
            ProofTree::InScope => break,
            ProofTree::Step { children, .. } => {
                if children.len() > 1 {
                    return None;
                }
                rev.push(cur);
                if let Some(child) = children.first() {
                    cur = child;
                } else {
                    break;
                }
            }
        }
    }
    if rev.len() < 2 {
        return None;
    }
    rev.reverse();
    Some(rev)
}

fn format_forward_chain(chain: &[&ProofTree], indent: usize, lines: &mut Vec<String>) {
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 2);
    for (idx, step) in chain.iter().enumerate() {
        let ProofTree::Step {
            goal_text,
            theorem_signature,
            explicit_given,
            ..
        } = step
        else {
            continue;
        };
        if idx == 0 {
            lines.push(format!("{pad}. notice: {goal_text}"));
        } else {
            lines.push(format!("{inner}thus: {goal_text}"));
        }
        lines.push(format!(
            "{inner}by: {}",
            format_citation(theorem_signature, explicit_given)
        ));
    }
}

fn format_sub_proof(tree: &ProofTree, indent: usize, lines: &mut Vec<String>) {
    if let Some(chain) = try_flatten_linear_chain(tree) {
        format_forward_chain(&chain, indent, lines);
        return;
    }
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 2);
    if let ProofTree::Step {
        goal_text,
        theorem_signature,
        explicit_given,
        children,
        ..
    } = tree
    {
        lines.push(format!("{pad}. have: {goal_text}"));
        lines.push(format!(
            "{inner}by: {}",
            format_citation(theorem_signature, explicit_given)
        ));
        if !children.is_empty() {
            lines.push(format!("{inner}because:"));
            for child in children {
                format_sub_proof(child, indent + 2, lines);
            }
        }
    }
}

// =============================================================================
// Free-variable / mention helpers
// =============================================================================

fn key_mentions_any(key: &str, vars: &HashSet<String>) -> bool {
    vars.iter().any(|v| key_mentions_ident(key, v))
}

fn key_mentions_ident(key: &str, ident: &str) -> bool {
    let bytes = key.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'"' {
            i += 1;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < len {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'\\' {
            i += 1;
            if i < len && bytes[i] == b'\\' {
                i += 1;
            }
            while i < len
                && (is_ident_char(bytes[i])
                    || matches!(bytes[i], b'.' | b':' | b'/' | b'?'))
            {
                i += 1;
            }
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let prev_dot =
                i > 0 && bytes[i - 1] == b'.' && !(i >= 3 && &bytes[i - 3..i] == b"...");
            let start = i;
            i += 1;
            while i < len && is_ident_char(bytes[i]) {
                i += 1;
            }
            if !prev_dot && &key[start..i] == ident {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

pub(super) fn prop_fact_mentions(fact: &PropFact, ident: &str) -> bool {
    match fact {
        PropFact::Type(tf) => match tf {
            TypeFact::Is { subject, ty, .. } => {
                key_mentions_ident(subject, ident) || key_mentions_ident(ty, ident)
            }
            TypeFact::RefinedIs {
                subject,
                ty,
                base_ty,
                ..
            } => {
                key_mentions_ident(subject, ident)
                    || key_mentions_ident(ty, ident)
                    || key_mentions_ident(base_ty, ident)
            }
            TypeFact::Spec {
                subject, target, ..
            } => key_mentions_ident(subject, ident) || key_mentions_ident(target, ident),
            TypeFact::MemberOf {
                subject,
                collection,
            } => key_mentions_ident(subject, ident) || key_mentions_ident(collection, ident),
            TypeFact::InfixSpec {
                subject,
                args,
                target,
                ..
            } => {
                key_mentions_ident(subject, ident)
                    || key_mentions_ident(target, ident)
                    || args.iter().any(|a| key_mentions_ident(a, ident))
            }
            TypeFact::FunctionType { subject, .. } => key_mentions_ident(subject, ident),
        },
        PropFact::Eq { left, right } | PropFact::Neq { left, right } => {
            key_mentions_ident(left, ident) || key_mentions_ident(right, ident)
        }
        PropFact::Not(inner) => prop_fact_mentions(inner, ident),
        PropFact::AllOf(v) | PropFact::AnyOf(v) | PropFact::OneOf(v) => {
            v.iter().any(|p| prop_fact_mentions(p, ident))
        }
        PropFact::If {
            premises,
            conclusions,
        } => {
            premises.iter().any(|p| prop_fact_mentions(p, ident))
                || conclusions.iter().any(|c| prop_fact_mentions(c, ident))
        }
        PropFact::Iff { left, right } => {
            prop_fact_mentions(left, ident) || prop_fact_mentions(right, ident)
        }
        PropFact::Quantified {
            binder_facts,
            conditions,
            body,
            ..
        } => {
            binder_facts.iter().any(|p| prop_fact_mentions(p, ident))
                || conditions.iter().any(|p| prop_fact_mentions(p, ident))
                || body.iter().any(|p| prop_fact_mentions(p, ident))
        }
        PropFact::Atom(atom) => match atom {
            AtomFact::Binary { left, right, .. } => {
                key_mentions_ident(left, ident) || key_mentions_ident(right, ident)
            }
            AtomFact::Command { args, .. } | AtomFact::InfixCommand { args, .. } => {
                args.iter().any(|a| key_mentions_ident(a, ident))
            }
            AtomFact::FreshFor { symbol, target } => {
                key_mentions_ident(symbol, ident) || key_mentions_ident(target, ident)
            }
            AtomFact::Expr(s) => key_mentions_ident(s, ident),
        },
    }
}

/// Extracts all bare identifier names appearing in `fact` (excluding commands and member names).
pub(super) fn prop_fact_free_names(fact: &PropFact) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    collect_prop_fact_names(fact, &mut names);
    names
}

fn collect_key_names(key: &str, out: &mut BTreeSet<String>) {
    let bytes = key.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'"' {
            i += 1;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < len {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'\\' {
            i += 1;
            if i < len && bytes[i] == b'\\' {
                i += 1;
            }
            while i < len
                && (is_ident_char(bytes[i])
                    || matches!(bytes[i], b'.' | b':' | b'/' | b'?'))
            {
                i += 1;
            }
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let prev_dot =
                i > 0 && bytes[i - 1] == b'.' && !(i >= 3 && &bytes[i - 3..i] == b"...");
            let start = i;
            i += 1;
            while i < len && is_ident_char(bytes[i]) {
                i += 1;
            }
            let ident = &key[start..i];
            if !prev_dot && !ident.starts_with("mlg__") && ident != "_" {
                out.insert(ident.to_owned());
            }
            continue;
        }
        i += 1;
    }
}

fn collect_prop_fact_names(fact: &PropFact, out: &mut BTreeSet<String>) {
    match fact {
        PropFact::Type(tf) => match tf {
            TypeFact::Is { subject, ty, .. } => {
                collect_key_names(subject, out);
                collect_key_names(ty, out);
            }
            TypeFact::RefinedIs { subject, ty, .. } => {
                collect_key_names(subject, out);
                collect_key_names(ty, out);
            }
            TypeFact::Spec {
                subject, target, ..
            } => {
                collect_key_names(subject, out);
                collect_key_names(target, out);
            }
            TypeFact::MemberOf {
                subject,
                collection,
            } => {
                collect_key_names(subject, out);
                collect_key_names(collection, out);
            }
            TypeFact::InfixSpec {
                subject,
                args,
                target,
                ..
            } => {
                collect_key_names(subject, out);
                for a in args {
                    collect_key_names(a, out);
                }
                collect_key_names(target, out);
            }
            TypeFact::FunctionType { subject, .. } => collect_key_names(subject, out),
        },
        PropFact::Eq { left, right } | PropFact::Neq { left, right } => {
            collect_key_names(left, out);
            collect_key_names(right, out);
        }
        PropFact::Not(inner) => collect_prop_fact_names(inner, out),
        PropFact::AllOf(v) | PropFact::AnyOf(v) | PropFact::OneOf(v) => {
            for p in v {
                collect_prop_fact_names(p, out);
            }
        }
        PropFact::If {
            premises,
            conclusions,
        } => {
            for p in premises.iter().chain(conclusions) {
                collect_prop_fact_names(p, out);
            }
        }
        PropFact::Iff { left, right } => {
            collect_prop_fact_names(left, out);
            collect_prop_fact_names(right, out);
        }
        PropFact::Quantified {
            binder_facts,
            conditions,
            body,
            ..
        } => {
            for p in binder_facts.iter().chain(conditions).chain(body) {
                collect_prop_fact_names(p, out);
            }
        }
        PropFact::Atom(atom) => match atom {
            AtomFact::Binary { left, right, .. } => {
                collect_key_names(left, out);
                collect_key_names(right, out);
            }
            AtomFact::Command { args, .. } | AtomFact::InfixCommand { args, .. } => {
                for a in args {
                    collect_key_names(a, out);
                }
            }
            AtomFact::FreshFor { symbol, target } => {
                collect_key_names(symbol, out);
                collect_key_names(target, out);
            }
            AtomFact::Expr(s) => collect_key_names(s, out),
        },
    }
}

/// Checks whether a failed obligation can be placed at top-level (no `for:` needed)
/// or needs a nested-scope `for: (:label:)` anchor because it references variables
/// not in the item's outer scope.
pub(super) fn obligation_needs_nested_label(
    goal: &PropFact,
    context: &TypeContext,
) -> bool {
    let free = prop_fact_free_names(goal);
    free.iter()
        .any(|name| context.has_symbol(name) && !context.outer_symbols.contains(name))
}

thread_local! {
    static ACTIVE_OBLIGATION_RECORDER: std::cell::RefCell<Option<Vec<FailedObligation>>> =
        const { std::cell::RefCell::new(None) };
}

fn with_thread_obligation_recorder<R>(f: impl FnOnce() -> R) -> (R, Vec<FailedObligation>) {
    struct Guard {
        previous: Option<Vec<FailedObligation>>,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            let prev = self.previous.take();
            ACTIVE_OBLIGATION_RECORDER.with(|slot| {
                *slot.borrow_mut() = prev;
            });
        }
    }
    let previous = ACTIVE_OBLIGATION_RECORDER
        .with(|slot| std::mem::replace(&mut *slot.borrow_mut(), Some(Vec::new())));
    let guard = Guard { previous };
    let result = f();
    let recorded = ACTIVE_OBLIGATION_RECORDER
        .with(|slot| slot.borrow_mut().take())
        .unwrap_or_default();
    drop(guard);
    (result, recorded)
}

/// Records a failed requirement obligation when an `mlg justify` recording pass is active.
pub(super) fn record_failed_obligation(
    _registry: &SignatureRegistry,
    path: &Path,
    position: Option<SourcePosition>,
    context: &TypeContext,
    goal_prop: PropFact,
) {
    ACTIVE_OBLIGATION_RECORDER.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(obligations) = slot.as_mut() else {
            return;
        };
        let goal_text = render_prop_fact(&goal_prop);
        let needs_nested_label = obligation_needs_nested_label(&goal_prop, context);
        // Avoid recording identical duplicate obligations on the same item/scope/goal.
        if obligations.iter().any(|existing| {
            existing.path == path
                && existing.item_index == context.current_item_index
                && existing.existing_label == context.active_label
                && existing.row == position.map(|p| p.row)
                && existing.goal_text == goal_text
        }) {
            return;
        }
        obligations.push(FailedObligation {
            path: path.to_path_buf(),
            item_index: context.current_item_index,
            item_signature: context.current_item_signature.clone(),
            row: position.map(|p| p.row),
            existing_label: context.active_label.clone(),
            needs_nested_label,
            context: context.clone(),
            goal_prop,
            goal_text,
        });
    });
}

/// Synthesizes justifications for all failed obligations in `files` (filtered to `target_paths`
/// if non-empty) up to `max_depth`.
#[derive(Clone, Debug)]
pub(crate) struct ProofTreePlan {
    pub(crate) path: PathBuf,
    pub(crate) item_index: usize,
    pub(crate) row: Option<usize>,
    pub(crate) existing_label: Option<String>,
    pub(crate) needs_nested_label: bool,
    pub(crate) goal_text: String,
    pub(crate) proof: ProofTree,
}

pub(crate) struct JustifySearchReport {
    pub(crate) solved: Vec<ProofTreePlan>,
    pub(crate) unsolved: Vec<(PathBuf, usize, Option<usize>, String)>,
}

pub(crate) fn run_justify_search(
    files: &[ParsedSourceFile],
    target_paths: &[PathBuf],
    max_depth: usize,
) -> JustifySearchReport {
    let mut event_log = EventLog::new();
    let mut registry = SignatureRegistry::default();
    for file in files {
        collect_document_definitions(file, &mut registry, &mut event_log);
    }
    registry.justification_cycles = compute_justification_cycles(&registry);
    collect_numeric_specifications(files, &mut registry, &mut event_log);

    let ((), obligations) = with_thread_obligation_recorder(|| {
        for file in files {
            if !target_paths.is_empty()
                && !target_paths
                    .iter()
                    .any(|t| paths_match_file(t, &file.path))
            {
                continue;
            }
            validate_document_types(file, &registry, &mut event_log);
        }
    });

    let index = RuleIndex::build(&registry);
    let mut solved = Vec::new();
    let mut unsolved = Vec::new();

    for obligation in obligations {
        if let Some(tree) = search_obligation(&obligation, &index, &registry, max_depth) {
            if !matches!(tree, ProofTree::InScope) {
                solved.push(ProofTreePlan {
                    path: obligation.path,
                    item_index: obligation.item_index,
                    row: obligation.row,
                    existing_label: obligation.existing_label,
                    needs_nested_label: obligation.needs_nested_label,
                    goal_text: obligation.goal_text,
                    proof: tree,
                });
            }
        } else {
            unsolved.push((
                obligation.path,
                obligation.item_index,
                obligation.row,
                obligation.goal_text,
            ));
        }
    }

    JustifySearchReport { solved, unsolved }
}

fn paths_match_file(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
