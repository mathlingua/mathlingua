use super::*;
use crate::frontend::formulation::{parse_author_header, parse_resource_header};
use rustc_hash::FxHashMap;
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Debug, Default)]
pub struct RenderRegistry {
    /// Map from canonical command signature to the rendering data for that command.
    pub(super) commands: FxHashMap<String, CommandRender>,
    /// Top-level `Views:` render rules, keyed by canonical command signature.
    pub(super) views: FxHashMap<String, ViewRender>,
    /// Direct supertype signatures extended by each declared type (e.g.
    /// `\set.of.sets -> [\set]`), used to resolve inherited refinements.
    pub(super) type_parents: FxHashMap<String, Vec<String>>,
    /// Render templates for capabilities where the described item is callable,
    /// such as `R(a_, b_) :-> ...` with `written: "a_? \: R \: b_?"`.
    pub(super) provided_calls: Vec<ProvidedCallRender>,
    /// Render templates for capabilities exposed as members of the described
    /// item, such as `x.inv :=> ...` with `written: "x+?^{-1}"`.
    pub(super) provided_members: Vec<ProvidedMemberRender>,
    /// Collection-wide aliases for rendering plain names as LaTeX fragments.
    pub(super) writing: FxHashMap<String, String>,
    /// Per-mapping rendering rules declared by documented `writing:`/`as:`
    /// groups on mapping-shaped `Declares:` items.
    pub(super) mapping_writing: Vec<MappingWritingRender>,
    /// Explicit `Documented:called:` rendering overrides for top-level `Topic:`
    /// items, keyed by the raw `#some.name` heading string. Topics without an
    /// override are title-cased from their heading at render time.
    pub(super) topic_titles: FxHashMap<String, String>,
    /// Bibliographic metadata keyed by the dotted path after the `$` sigil.
    pub(super) resources: FxHashMap<String, ResourceRender>,
    /// Person metadata keyed by the dotted path after the `@` sigil.
    pub(super) people: FxHashMap<String, PersonRender>,
    /// Lowercased, whitespace-normalized person display names mapped to `@` handles.
    pub(super) person_names: FxHashMap<String, String>,
    /// Whether resolved command renderings should carry clickable reference keys.
    pub(super) link_references: bool,
    /// Item-local expression aliases declared in `Appendix: . aliases:`.
    pub(super) local_aliases: Vec<LocalAliasRender>,
    /// Indices into `local_aliases` currently being expanded (cycle guard).
    pub(super) active_local_aliases: Vec<usize>,
}

#[derive(Clone, Debug)]
pub(super) struct ViewRender {
    pub(super) signature: String,
    pub(super) header_parameters: Vec<String>,
    pub(super) canonical: bool,
    pub(super) bidirectional: bool,
    pub(super) left_subject: String,
    pub(super) right_subject: String,
    pub(super) left_target_sig: Option<String>,
    pub(super) right_target_sig: Option<String>,
    pub(super) called_template: Option<String>,
    pub(super) forward_written: String,
    pub(super) reverse_written: Option<String>,
    pub(super) has_explicit_forward_written: bool,
    pub(super) has_explicit_reverse_written: bool,
}

#[derive(Clone, Debug)]
pub(in crate::backend::view) struct LocalAliasRender {
    pub(super) alias: ExpressionAlias,
    pub(super) written: Option<String>,
}

impl RenderRegistry {
    /// Returns a copy of this registry with the given `name -> LaTeX body` writing
    /// overrides applied on top of the collection-wide aliases.
    ///
    /// Item-level `Writing:` sections use this so an identifier renders differently
    /// within one item without disturbing the rest of the collection. An empty
    /// override set returns an unchanged clone.
    pub(in crate::backend::view) fn with_writing_overrides<I>(&self, overrides: I) -> RenderRegistry
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut scoped = self.clone();
        for (name, body) in overrides {
            scoped.writing.insert(name, body);
        }
        scoped
    }

    pub(super) fn with_link_references(&self, link_references: bool) -> RenderRegistry {
        let mut copy = self.clone();
        copy.link_references = link_references;
        copy
    }

    pub(in crate::backend::view) fn with_local_aliases(
        &self,
        aliases: Vec<LocalAliasRender>,
    ) -> RenderRegistry {
        let mut copy = self.clone();
        copy.local_aliases = aliases;
        copy.active_local_aliases.clear();
        copy
    }

    pub(in crate::backend::view) fn without_local_aliases(&self) -> RenderRegistry {
        let mut copy = self.clone();
        copy.local_aliases.clear();
        copy.active_local_aliases.clear();
        copy
    }

    pub(in crate::backend::view) fn has_local_aliases(&self) -> bool {
        !self.local_aliases.is_empty()
    }

    pub(super) fn with_active_local_alias(&self, index: usize) -> RenderRegistry {
        let mut copy = self.clone();
        copy.active_local_aliases.push(index);
        copy
    }

    /// Returns `(name_with_sigil, summary)` pairs for every `Resource:` entry in
    /// the collection (e.g. `("$ahlfors.1979", "Complex Analysis (Lars V. Ahlfors)")`).
    pub(crate) fn resource_summaries(&self) -> Vec<(String, String)> {
        let mut entries = self
            .resources
            .iter()
            .map(|(key, resource)| {
                let title = resource
                    .title
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let detail = if title.is_empty() {
                    "resource".to_string()
                } else if resource.authors.is_empty() {
                    title
                } else {
                    format!("{title} ({})", resource.authors.join(", "))
                };
                (format!("${key}"), detail)
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }
}

#[derive(Clone, Debug)]
pub(super) struct ResourceRender {
    title: String,
    authors: Vec<String>,
    url: Option<String>,
    /// Physical PDF page on which logical page 1 appears.
    offset: u64,
}

#[derive(Clone, Debug)]
pub(super) struct PersonRender {
    primary_name: String,
    reference_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::backend::view) struct RenderedResourceReference {
    pub text: String,
    pub href: Option<String>,
    pub reference_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::backend::view) struct RenderedPersonReference {
    pub text: String,
    pub reference_key: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct CommandRender {
    pub(super) subject_variable: Option<String>,
    pub(super) parameters: Vec<String>,
    pub(super) variadic_parameters: Vec<(VariadicParameter, usize, usize)>,
    pub(super) mapping_parameter: Option<MappingParameterRender>,
    /// The form used wherever the item is named inline, such as `X is \foo`.
    pub(super) called: String,
    pub(super) called_source: CalledRenderSource,
    pub(super) written: Option<String>,
    /// The `called:` template, kept apart from [`Self::called`] so that a card
    /// title can show both forms even when the `written:` form is the one that
    /// names the item inline.
    pub(super) called_template: Option<String>,
}

impl CommandRender {
    pub(super) fn render_called(&self, substitutions: &HashMap<String, String>) -> String {
        match self.called_source {
            CalledRenderSource::Called => render_called_template(&self.called, substitutions),
            CalledRenderSource::Written => substitute_math_template(&self.called, substitutions),
        }
    }

    /// The `written:` template to use for these substitutions, or `None` when it is
    /// absent — either not written at all, or effectively missing because it is a
    /// top-level `@[vars]{…}` conditional with no fallback whose variables are unbound
    /// (see [`template_is_present`]). Callers fall back to `called:` in that case.
    pub(super) fn effective_written(
        &self,
        substitutions: &HashMap<String, String>,
    ) -> Option<&str> {
        self.written
            .as_deref()
            .filter(|written| template_is_present(written, substitutions))
    }

    /// The card title for this item.
    ///
    /// An item documented with both a `called:` and a `written:` form is titled
    /// with both: the name, a wide space, then the muted notation (see
    /// [`join_title_parts`]). With only one of them the title is just that form,
    /// exactly as it names the item inline.
    pub(super) fn render_title(&self, substitutions: &HashMap<String, String>) -> String {
        match (&self.called_template, self.effective_written(substitutions)) {
            (Some(called), Some(written)) => join_title_parts(
                &render_called_template(called, substitutions),
                &substitute_math_template(written, substitutions),
            ),
            _ => self.render_called(substitutions),
        }
    }
}

/// Template bindings that are specific to a mapping-parameter header.  The
/// associated mapping is rendered as its body at a mapping-literal invocation,
/// while selector placeholders render as the concrete parameters selected by
/// the caller.
#[derive(Clone, Debug)]
pub(super) struct MappingParameterRender {
    pub(super) owner: String,
    pub(super) selectors: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) struct ProvidedCallRender {
    pub(super) owner_subject: String,
    pub(super) function_name: String,
    pub(super) parameters: Vec<String>,
    pub(super) written: String,
}

#[derive(Clone, Debug)]
pub(super) struct ProvidedMemberRender {
    pub(super) owner_subject: String,
    pub(super) member_name: String,
    pub(super) parameters: Vec<String>,
    pub(super) written: String,
}

#[derive(Clone, Debug)]
pub(super) struct MappingWritingRender {
    pub(super) function_name: String,
    pub(super) parameters: Vec<String>,
    pub(super) magnetic: bool,
    pub(super) invocation_written: Option<String>,
    pub(super) mapping_written: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CalledRenderSource {
    Called,
    Written,
}

pub(super) struct RenderEntry {
    /// Canonical command signature used as the registry key.
    signature: String,
    /// Rendering metadata stored for that signature.
    render: CommandRender,
}

/// Joins the two halves of a two-part card title as `<called>  <written>`.
///
/// The human name and its notation are set apart by a wide space rather than a
/// colon — a math-mode colon is a relation and reads as part of the formula — and
/// the notation is wrapped in [`TITLE_WRITTEN_CLASS`] so the viewer renders it
/// muted: a secondary "and here is its symbol", not a second competing title.
pub(in crate::backend::view) fn join_title_parts(called: &str, written: &str) -> String {
    format!("{called}\\quad\\htmlClass{{{TITLE_WRITTEN_CLASS}}}{{{written}}}")
}

pub fn build_render_registry(
    files: &[ParsedSourceFile],
) -> RenderRegistry {
    let mut registry = RenderRegistry::default();

    for file in files {
        for item in &file.document.items {
            collect_writing_aliases(item, &mut registry);
            collect_mapping_writing(item, &mut registry);
            collect_person(item, &mut registry);
        }
    }

    for file in files {
        for item in &file.document.items {
            collect_resource(item, &mut registry);
            for entry in render_entries(item) {
                registry.commands.insert(entry.signature, entry.render);
            }
            collect_provided_call_render_rules(item, &mut registry);
            collect_topic_title(item, &mut registry);
            collect_type_parents(item, &mut registry);
            collect_view_render(item, &mut registry);
        }
    }

    inherit_equivalent_renders(files, &mut registry);

    registry
}

impl RenderRegistry {
    /// Walks direct and transitive supertypes of `base_signature` in breadth-first
    /// order, also including the bare head of tailed signatures (`\function` for
    /// `\function:on:to`).
    pub(super) fn ancestor_type_signatures(&self, base_signature: &str) -> Vec<String> {
        let mut visited = HashSet::new();
        visited.insert(base_signature.to_owned());
        let mut queue = VecDeque::new();
        queue.push_back(base_signature.to_owned());
        let mut ancestors = Vec::new();

        while let Some(current) = queue.pop_front() {
            if !current.starts_with("\\:")
                && let Some((head, _)) = current.split_once(':')
                && visited.insert(head.to_owned())
            {
                ancestors.push(head.to_owned());
                queue.push_back(head.to_owned());
            }

            if let Some(parents) = self.type_parents.get(&current) {
                for parent in parents {
                    if visited.insert(parent.clone()) {
                        ancestors.push(parent.clone());
                        queue.push_back(parent.clone());
                    }
                }
            }
        }

        ancestors
    }

    /// Resolves a refinement part against `direct_signature` first, and then
    /// against `base_signature`'s ancestor supertypes. Returns
    /// `(resolved_signature, render, is_direct)`.
    pub(super) fn resolve_refined_command_part<'a>(
        &'a self,
        base_signature: &str,
        refinement_prefix: &str,
        direct_signature: &str,
    ) -> Option<(String, &'a CommandRender, bool)> {
        if let Some(render) = self.commands.get(direct_signature) {
            return Some((direct_signature.to_owned(), render, true));
        }

        for anc_sig in self.ancestor_type_signatures(base_signature) {
            let candidate = if let Some(inner) =
                anc_sig.strip_prefix("\\:").and_then(|s| s.strip_suffix(":/"))
            {
                format!("\\:{refinement_prefix}::{inner}:/")
            } else if let Some(inner) = anc_sig.strip_prefix('\\') {
                format!("\\{refinement_prefix}::{inner}")
            } else {
                continue;
            };
            if let Some(render) = self.commands.get(&candidate) {
                return Some((candidate, render, false));
            }
        }

        None
    }
}

fn inherit_equivalent_renders(files: &[ParsedSourceFile], registry: &mut RenderRegistry) {
    let equivalents: Vec<&EquivalentGroup> = files
        .iter()
        .flat_map(|file| &file.document.items)
        .filter_map(|item| match item {
            TopLevelItem::Equivalent(group) => Some(group),
            _ => None,
        })
        .collect();

    loop {
        let mut progress = false;
        for group in &equivalents {
            for entry in command_header_signatures(&group.heading) {
                if registry.commands.contains_key(&entry.signature) {
                    continue;
                }
                let Some(inherited) = inherit_equivalent_command_render(&entry, group, registry)
                else {
                    continue;
                };
                registry.commands.insert(entry.signature, inherited);
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
}

fn inherit_equivalent_command_render(
    entry: &CommandHeaderSignature,
    group: &EquivalentGroup,
    registry: &RenderRegistry,
) -> Option<CommandRender> {
    for expression in &group.to.arguments {
        let Some((member_signature, member_args)) = equivalent_to_render_member(expression) else {
            continue;
        };
        let Some(member_render) = registry.commands.get(&member_signature) else {
            continue;
        };
        if member_render.parameters.len() != member_args.len() {
            continue;
        }
        let mut mapping = HashMap::new();
        for (member_param, header_arg) in member_render.parameters.iter().zip(&member_args) {
            insert_parameter_substitution(&mut mapping, member_param, header_arg.clone());
        }
        return Some(CommandRender {
            subject_variable: member_render.subject_variable.clone(),
            parameters: entry.parameters.clone(),
            variadic_parameters: entry.variadic_parameters.clone(),
            mapping_parameter: entry.mapping_parameter.clone(),
            called: rename_template_placeholders(&member_render.called, &mapping),
            called_source: member_render.called_source,
            written: member_render
                .written
                .as_deref()
                .map(|template| rename_template_placeholders(template, &mapping)),
            called_template: member_render
                .called_template
                .as_deref()
                .map(|template| rename_template_placeholders(template, &mapping)),
        });
    }
    None
}

fn equivalent_to_render_member(expression: &Expression) -> Option<(String, Vec<String>)> {
    match &expression.kind {
        ExpressionKind::Grouped { expression, .. } => equivalent_to_render_member(expression),
        ExpressionKind::Command(command) => {
            let arg_exprs: Vec<&Expression> = command
                .head_args
                .iter()
                .flat_map(|args| args.expressions.iter())
                .chain(
                    command
                        .tail
                        .iter()
                        .flat_map(|part| part.args.iter())
                        .flat_map(|args| args.expressions.iter()),
                )
                .chain(
                    command
                        .paren_args
                        .iter()
                        .flat_map(|args| args.expressions.iter()),
                )
                .collect();
            let args = render_bare_name_arguments(&arg_exprs)?;
            Some((command_expression_signature(command), args))
        }
        ExpressionKind::InfixCommand {
            left,
            command,
            right,
        } => {
            let arg_exprs: Vec<&Expression> = std::iter::once(left.as_ref())
                .chain(
                    command
                        .head_args
                        .iter()
                        .flat_map(|args| args.expressions.iter()),
                )
                .chain(
                    command
                        .tail
                        .iter()
                        .flat_map(|part| part.args.iter())
                        .flat_map(|args| args.expressions.iter()),
                )
                .chain(std::iter::once(right.as_ref()))
                .collect();
            let args = render_bare_name_arguments(&arg_exprs)?;
            Some((infix_command_signature(command), args))
        }
        ExpressionKind::InfixSpecStatement {
            subjects,
            spec,
            right,
        } => {
            let [left] = subjects.as_slice() else {
                return None;
            };
            let arg_exprs: Vec<&Expression> = std::iter::once(left)
                .chain(
                    spec.head_args
                        .iter()
                        .flat_map(|args| args.expressions.iter()),
                )
                .chain(
                    spec.tail
                        .iter()
                        .flat_map(|part| part.args.iter())
                        .flat_map(|args| args.expressions.iter()),
                )
                .chain(std::iter::once(right.as_ref()))
                .collect();
            let args = render_bare_name_arguments(&arg_exprs)?;
            Some((infix_spec_signature(spec), args))
        }
        _ => None,
    }
}

fn render_bare_name_arguments(expressions: &[&Expression]) -> Option<Vec<String>> {
    expressions
        .iter()
        .map(|expression| match &expression.kind {
            ExpressionKind::Name(name) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

fn collect_type_parents(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Declares(group) = item else {
        return;
    };

    let mut parents = Vec::new();
    if let DeclaresTarget::Declaration(statement) = &group.declares.argument {
        collect_declaration_relation_parents(&statement.relation, &mut parents);
    }
    if let Some(extends) = &group.extends {
        for item in &extends.arguments {
            collect_declaration_relation_parents(&item.statement.relation, &mut parents);
        }
    }
    if let Some(specifies) = &group.specifies {
        for item in &specifies.arguments {
            collect_specifies_via_parents(item, &mut parents);
        }
    }
    if parents.is_empty() {
        return;
    }

    for entry in command_header_signatures(&group.heading) {
        let slot = registry.type_parents.entry(entry.signature).or_default();
        for parent in &parents {
            if !slot.contains(parent) {
                slot.push(parent.clone());
            }
        }
    }
}

fn collect_specifies_via_parents(item: &IsOrViaItem, parents: &mut Vec<String>) {
    match item {
        IsOrViaItem::IsVia(statement) => {
            collect_type_expression_parent(&statement.is_statement.ty, parents);
        }
        IsOrViaItem::Labeled { item, .. } => collect_specifies_via_parents(item, parents),
        IsOrViaItem::Declaration(_) => {}
    }
}

fn collect_declaration_relation_parents(
    relation: &Option<DeclarationRelation>,
    parents: &mut Vec<String>,
) {
    match relation {
        Some(DeclarationRelation::Is(ty)) => collect_type_expression_parent(ty, parents),
        Some(DeclarationRelation::InfixSpec { spec, .. }) => {
            let mut base = spec.clone();
            base.refinement = None;
            parents.push(infix_spec_signature(&base));
        }
        _ => {}
    }
}

fn collect_type_expression_parent(ty: &TypeExpression, parents: &mut Vec<String>) {
    match ty {
        TypeExpression::Command(command) => {
            parents.push(command_expression_signature(command));
        }
        TypeExpression::RefinedCommand(command) => {
            parents.push(refined_command_base_signature(command));
        }
        _ => {}
    }
}

/// Resolves a `$resource` citation to its human-readable label and optional URL.
pub(in crate::backend::view) fn render_resource_reference(
    reference: &ResourceHeader,
    registry: &RenderRegistry,
) -> RenderedResourceReference {
    let key = reference.parts.join(".");
    let Some(resource) = registry.resources.get(&key) else {
        let mut fallback = format!("${key}");
        if let Some(part) = &reference.part {
            fallback.push_str(&format!(":part{{{part}}}"));
        }
        if let Some(chapter) = &reference.chapter {
            fallback.push_str(&format!(":chapter{{{chapter}}}"));
        }
        if let Some(section) = &reference.section {
            fallback.push_str(&format!(":section{{{section}}}"));
        }
        if let Some(page) = reference.page {
            fallback.push_str(&format!(":page{{{page}}}"));
        }
        if let Some(offset) = reference.offset {
            fallback.push_str(&format!(":offset{{{offset}}}"));
        }
        return RenderedResourceReference {
            text: fallback,
            href: None,
            reference_key: None,
        };
    };

    let mut text = if resource.authors.is_empty() {
        resource.title.clone()
    } else {
        format!("{} ({})", resource.title, resource.authors.join(", "))
    };
    if let Some(part) = &reference.part {
        text.push_str(&format!(", Part {part}"));
    }
    if let Some(chapter) = &reference.chapter {
        text.push_str(&format!(", Ch. {chapter}"));
    }
    if let Some(section) = &reference.section {
        text.push_str(&format!(", §{section}"));
    }
    let href = resource.url.as_ref().map(|url| {
        if let Some(page) = reference.page
            && is_pdf_url(url)
        {
            let effective_offset = reference.offset.unwrap_or(resource.offset);
            let physical_page = page.saturating_add(effective_offset.saturating_sub(1));
            return format!(
                "{}#page={physical_page}",
                url.split('#').next().unwrap_or(url)
            );
        }
        url.clone()
    });
    let ref_key = registry
        .link_references
        .then(|| reference_key(&format!("${key}")));

    RenderedResourceReference {
        text,
        href,
        reference_key: ref_key,
    }
}

/// Resolves an author/person reference (either an `@handle` or a display name
/// matching a registered `Person:` item) to its display label and optional
/// clickable reference key.
pub(in crate::backend::view) fn render_person_reference(
    raw: &str,
    registry: &RenderRegistry,
) -> Option<RenderedPersonReference> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(header) = parse_author_header(trimmed) {
        let key = header.parts.join(".");
        let person = registry.people.get(&key)?;
        return Some(RenderedPersonReference {
            text: person.primary_name.clone(),
            reference_key: registry
                .link_references
                .then(|| person.reference_key.clone()),
        });
    }

    let normalized = normalize_person_name(trimmed);
    let handle = registry.person_names.get(&normalized)?;
    let person = registry.people.get(handle)?;
    Some(RenderedPersonReference {
        text: trimmed.to_string(),
        reference_key: registry
            .link_references
            .then(|| person.reference_key.clone()),
    })
}

/// Resolves the rendered title for a top-level `Topic:` heading string.
///
/// Uses the topic's explicit `Documented:called:` override when present, otherwise
/// title-cases the dotted heading path (so `#real.analysis` renders as "Real
/// Analysis").
pub(in crate::backend::view) fn resolve_topic_heading_latex(
    heading: Option<&str>,
    registry: &RenderRegistry,
) -> Option<String> {
    let header = parse_topic_header(heading?).ok()?;
    let text = registry
        .topic_titles
        .get(&topic_heading_key(&header.parts))
        .cloned()
        .unwrap_or_else(|| title_case_label(&header.parts.join(".")));
    render_documented_text_latex("called", &text)
}

/// Parses one item-level `Writing:` alias body into its `(name, LaTeX body)` pair,
/// or `None` when the text is not a `name :~> body` alias with a plain-name subject.
pub(in crate::backend::view) fn writing_alias_override(text: &str) -> Option<(String, String)> {
    let alias = parse_writing_alias(text).ok()?;
    let FormOrDeclarationKind::Name(name) = alias.form.kind else {
        return None;
    };
    Some((name, alias.body))
}

/// Parses one item-level `Appendix: . aliases: . alias:` entry into a local
/// alias render rule, or `None` if it is not an expression alias.
pub(in crate::backend::view) fn parse_local_alias_render(
    text: &str,
    written: Option<String>,
) -> Option<LocalAliasRender> {
    let alias = crate::frontend::formulation::parse_expression_alias(text).ok()?;
    Some(LocalAliasRender { alias, written })
}

pub(in crate::backend::view) fn build_linked_render_registry(
    files: &[ParsedSourceFile],
) -> RenderRegistry {
    let mut registry = build_render_registry(files);
    registry.link_references = true;
    registry
}

pub(in crate::backend::view) fn definition_reference_keys_for_heading(
    heading: Option<&str>,
) -> Vec<String> {
    let Some(heading) = heading else {
        return Vec::new();
    };
    if let Ok(header) = parse_command_header(heading) {
        return command_header_signatures(&header)
            .into_iter()
            .map(|signature| reference_key(&signature.signature))
            .collect();
    }
    if let Ok(header) = parse_resource_header(heading) {
        return vec![reference_key(&format!("${}", header.parts.join(".")))];
    }
    if let Ok(header) = parse_author_header(heading) {
        return vec![reference_key(&format!("@{}", header.parts.join(".")))];
    }
    Vec::new()
}

pub(in crate::backend::view) fn render_formulation_latex(
    text: &str,
    registry: &RenderRegistry,
) -> Option<String> {
    render_parsed_formulation_latex(text, registry)
        .or_else(|| render_simple_set_spec_latex(text, registry))
}

pub(in crate::backend::view) fn render_writing_alias_latex(
    text: &str,
    _registry: &RenderRegistry,
) -> Option<String> {
    let alias = parse_writing_alias(text).ok()?;
    let FormOrDeclarationKind::Name(name) = alias.form.kind else {
        return None;
    };

    Some(format!(
        "\\textrm{{{}}} \\mathrel{{:\\!\\rightsquigarrow}} {}",
        escape_latex_text(&name),
        alias.body
    ))
}

pub(in crate::backend::view) fn render_documented_text_latex(
    label: &str,
    text: &str,
) -> Option<String> {
    match label {
        "called" => Some(render_called_display_template(text)),
        "written" | "forwardWritten" | "reverseWritten" => {
            Some(render_written_display_template(text))
        }
        _ => None,
    }
}

pub(super) fn command_reference_latex(
    signature: &str,
    latex: String,
    registry: &RenderRegistry,
) -> String {
    command_references_latex(&[signature], latex, registry)
}

pub(super) fn command_references_latex(
    signatures: &[&str],
    latex: String,
    registry: &RenderRegistry,
) -> String {
    let non_empty: Vec<&str> = signatures.iter().copied().filter(|s| !s.is_empty()).collect();
    if registry.link_references && !non_empty.is_empty() {
        let keys = non_empty
            .into_iter()
            .map(reference_key)
            .collect::<Vec<_>>()
            .join(":");
        format!("\\htmlData{{mlg-ref={keys}}}{{{latex}}}")
    } else {
        latex
    }
}

pub(in crate::backend::view) fn render_group_heading_latex(
    kind: &str,
    heading: Option<&str>,
    primary_inline_argument: Option<&str>,
    registry: &RenderRegistry,
) -> Option<String> {
    if !supports_resolved_group_heading(kind) {
        return None;
    }

    let header = parse_command_header(heading?).ok()?;
    let signature = command_header_signature(&header);
    if kind == "Views"
        && let Some(view) = registry.views.get(&signature)
    {
        return Some(render_views_group_heading_latex(&header, view, registry));
    }
    let render = registry.commands.get(&signature)?;

    if kind == "Refines"
        && let Some(latex) =
            render_refines_group_heading_latex(&header, primary_inline_argument, render, registry)
    {
        return Some(latex);
    }

    let substitutions = command_header_substitutions(&header, registry);

    Some(render.render_title(&substitutions))
}

fn render_views_group_heading_latex(
    header: &CommandHeader,
    view: &ViewRender,
    registry: &RenderRegistry,
) -> String {
    let mut substitutions = command_header_substitutions(header, registry);
    substitutions.insert(
        view.left_subject.clone(),
        escape_math_identifier(&view.left_subject, registry),
    );
    substitutions.insert(
        view.right_subject.clone(),
        escape_math_identifier(&view.right_subject, registry),
    );

    let forward_latex = substitute_math_template(&view.forward_written, &substitutions);
    let written_latex = if view.bidirectional {
        if let Some(reverse) = &view.reverse_written
            && (view.has_explicit_reverse_written || !view.has_explicit_forward_written)
        {
            let reverse_latex = substitute_math_template(reverse, &substitutions);
            if view.has_explicit_forward_written || view.has_explicit_reverse_written {
                format!("{forward_latex},\\; {reverse_latex}")
            } else {
                forward_latex
            }
        } else {
            forward_latex
        }
    } else {
        forward_latex
    };

    if let Some(called) = &view.called_template {
        join_title_parts(&render_called_template(called, &substitutions), &written_latex)
    } else {
        written_latex
    }
}

/// The `name ::= …` destructuring lines to show beneath a definition card's
/// title, one per named-destructuring header parameter (e.g. `H ::= (X', *', e')`).
/// Empty when the group has no command heading or no destructured parameters.
pub(in crate::backend::view) fn render_group_parameter_destructurings(
    kind: &str,
    heading: Option<&str>,
    registry: &RenderRegistry,
) -> Vec<String> {
    if !supports_resolved_group_heading(kind) {
        return Vec::new();
    }

    let Some(heading) = heading else {
        return Vec::new();
    };
    let Ok(header) = parse_command_header(heading) else {
        return Vec::new();
    };

    command_header_parameter_destructurings(&header, registry)
}

/// Renders a `Refines:` argument with its heading-implied base type made explicit.
///
/// The source may omit the `is <base>` relation because the base command is
/// already encoded after the final `::` in a refined command heading. The view
/// repeats it for readability without changing the parsed source or semantics.
/// Refined infix-spec headings are excluded because their base is a relation,
/// not a type suitable for an `is` suffix.
pub(in crate::backend::view) fn render_refines_section_latex(
    text: &str,
    heading: &str,
    registry: &RenderRegistry,
) -> Option<String> {
    let statement = parse_refined_declaration_statement(text).ok()?;
    if statement.relation.is_some() {
        return Some(render_declaration_statement(&statement, registry));
    }

    let header = parse_command_header(heading).ok()?;
    let CommandHeader::Refined(refined_header) = &header else {
        return None;
    };
    let base_signature = refined_command_header_base_signature(refined_header);
    let base_render = registry.commands.get(&base_signature)?;
    let unlinked = registry.with_link_references(false);
    let base_latex = base_render.render_called(&command_header_substitutions(&header, &unlinked));

    let full_statement = format!(
        "{} \\textrm{{ is }} {}",
        render_declaration_statement(&statement, &unlinked),
        base_latex
    );

    Some(command_reference_latex(&base_signature, full_statement, registry))
}

pub(super) fn render_refines_group_heading_latex(
    header: &CommandHeader,
    _refines_argument: Option<&str>,
    refinement_render: &CommandRender,
    registry: &RenderRegistry,
) -> Option<String> {
    let (base_signature, infix_spec) = match header {
        CommandHeader::Refined(refined_header) => {
            (refined_command_header_base_signature(refined_header), false)
        }
        CommandHeader::InfixSpec(spec) if spec.refinement.is_some() => {
            let mut base = spec.clone();
            base.refinement = None;
            (
                command_header_signature(&CommandHeader::InfixSpec(base)),
                true,
            )
        }
        _ => return None,
    };
    let refinement_latex =
        refinement_render.render_called(&command_header_substitutions(header, registry));
    let target_render = registry.commands.get(&base_signature)?;
    let target_latex = command_reference_latex(
        &base_signature,
        target_render.render_called(&command_header_substitutions(header, registry)),
        registry,
    );

    Some(if infix_spec {
        append_refinement_suffix(target_latex, vec![refinement_latex])
    } else {
        prepend_refinement_prefix(target_latex, vec![refinement_latex])
    })
}

pub(super) fn render_parsed_formulation_latex(
    text: &str,
    registry: &RenderRegistry,
) -> Option<String> {
    if let Ok(expression) = parse_expression(text) {
        return Some(render_expression(&expression, registry));
    }

    if let Ok(statement) = parse_is_via_statement(text) {
        return Some(render_is_via_statement(&statement, registry));
    }

    if let Ok(statement) = parse_refined_declaration_statement(text) {
        return Some(render_declaration_statement(&statement, registry));
    }

    parse_form_or_declaration(text)
        .ok()
        .map(|form| render_form_or_declaration(&form, registry))
}

pub(super) fn render_entries(item: &TopLevelItem) -> Vec<RenderEntry> {
    match item {
        TopLevelItem::Declares(group) => render_entries_from_parts(
            command_header_signatures(&group.heading),
            primary_declares_target_name(&group.declares.argument),
            group.documented.as_ref(),
        ),
        TopLevelItem::Defines(group) => render_entries_from_parts(
            command_header_signatures(&group.heading),
            primary_declaration_statement_name(&group.defines.argument),
            group.documented.as_ref(),
        ),
        TopLevelItem::Realizes(group) => render_entries_from_parts(
            command_header_signatures(&group.heading),
            primary_declaration_statement_name(&group.realizes.argument),
            group.documented.as_ref(),
        ),
        TopLevelItem::Refines(group) => render_refines_entries(
            command_header_signatures(&group.heading),
            primary_declaration_statement_name(&group.refines.argument),
            group.documented.as_ref(),
        ),
        TopLevelItem::States(group) => render_entries_from_parts(
            command_header_signatures(&group.heading),
            None,
            group.documented.as_ref(),
        ),
        TopLevelItem::Axiom(group) => {
            render_theorem_like_entries(group.heading.as_ref(), group.documented.as_ref())
        }
        TopLevelItem::Theorem(group) => {
            render_theorem_like_entries(group.heading.as_ref(), group.documented.as_ref())
        }
        TopLevelItem::Conjecture(group) => {
            render_theorem_like_entries(group.heading.as_ref(), group.documented.as_ref())
        }
        TopLevelItem::Example(group) => render_entries_from_parts(
            group
                .heading
                .as_ref()
                .map(command_header_signatures)
                .unwrap_or_default(),
            None,
            None,
        ),
        TopLevelItem::Equivalent(group) => render_entries_from_parts(
            command_header_signatures(&group.heading),
            None,
            group.documented.as_ref(),
        ),
        TopLevelItem::Views(group) => render_entries_from_parts(
            command_header_signatures(&group.heading),
            None,
            group.documented.as_ref(),
        ),
        _ => Vec::new(),
    }
}

pub(super) fn render_entries_from_parts(
    signatures: Vec<CommandHeaderSignature>,
    subject_variable: Option<String>,
    documented: Option<&DocumentedSection>,
) -> Vec<RenderEntry> {
    render_entries_from_parts_with_fallback(signatures, subject_variable, documented, None)
}

pub(super) fn render_refines_entries(
    signatures: Vec<CommandHeaderSignature>,
    subject_variable: Option<String>,
    documented: Option<&DocumentedSection>,
) -> Vec<RenderEntry> {
    let Some(documented) = documented else {
        return Vec::new();
    };

    let adjective = documented.arguments.iter().find_map(|item| match item {
        DocumentedItem::Adjective(group) => Some(&group.adjective),
        _ => None,
    });
    let written = documented.arguments.iter().find_map(|item| match item {
        DocumentedItem::Written(group) => Some(&group.written),
        _ => None,
    });

    let Some(adjective) = adjective else {
        return Vec::new();
    };

    // `Refines:` is named by an `adjective:` rather than a `called:`, so there is
    // no called form to pair with the written one and its title is unchanged.
    render_entries_from_signatures(
        signatures,
        subject_variable,
        Some((
            primary_adjective_text(adjective),
            CalledRenderSource::Called,
        )),
        written.map(primary_written_text),
        None,
    )
}

pub(super) fn primary_called_text(section: &CalledSection) -> String {
    section
        .arguments
        .first()
        .map(|text| text.0.clone())
        .unwrap_or_default()
}

pub(super) fn primary_adjective_text(section: &AdjectiveSection) -> String {
    section
        .arguments
        .first()
        .map(|text| text.0.clone())
        .unwrap_or_default()
}

pub(super) fn primary_written_text(section: &WrittenSection) -> String {
    section
        .arguments
        .first()
        .map(|text| text.0.clone())
        .unwrap_or_default()
}

// =============================================================================

/// The CSS class applied to the written form of a two-part card title.
///
/// Kept in sync with the web viewer: `latex-renderer.tsx` only trusts this exact
/// class, and the title CSS in `latex-renderer.module.css` mutes it. Changing the
/// name requires updating both.
const TITLE_WRITTEN_CLASS: &str = "mlg-title-written";

fn collect_person(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Person(group) = item else {
        return;
    };

    let key = group.heading.parts.join(".");
    let primary_name = group
        .person
        .arguments
        .first()
        .map(|name| name.0.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| title_case_label(&key));
    let ref_key = reference_key(&format!("@{key}"));

    registry.people.insert(
        key.clone(),
        PersonRender {
            primary_name,
            reference_key: ref_key,
        },
    );

    for name in &group.person.arguments {
        let normalized = normalize_person_name(&name.0);
        if !normalized.is_empty() {
            registry
                .person_names
                .entry(normalized)
                .or_insert_with(|| key.clone());
        }
    }
}

fn normalize_person_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn collect_resource(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Resource(group) = item else {
        return;
    };

    let mut title = None;
    let mut authors = Vec::new();
    let mut url = None;
    let mut offset = 1;

    for item in &group.resource.arguments {
        match item {
            ResourceItem::Title(group) => title = Some(group.title.argument.0.clone()),
            ResourceItem::Author(group) => {
                authors.extend(group.author.arguments.iter().map(|author| {
                    let trimmed = author.0.trim();
                    if let Ok(header) = parse_author_header(trimmed)
                        && let Some(person) = registry.people.get(&header.parts.join("."))
                    {
                        return person.primary_name.clone();
                    }
                    author.0.clone()
                }))
            }
            ResourceItem::Url(group) => url = Some(group.url.argument.0.clone()),
            ResourceItem::Offset(group) => {
                offset = group.offset.argument.0.parse::<u64>().unwrap_or(1).max(1)
            }
            _ => {}
        }
    }

    let key = group.heading.parts.join(".");
    registry.resources.insert(
        key.clone(),
        ResourceRender {
            title: title.unwrap_or_else(|| title_case_label(&key)),
            authors,
            url,
            offset,
        },
    );
}

fn is_pdf_url(url: &str) -> bool {
    url.split(['?', '#'])
        .next()
        .is_some_and(|path| path.to_ascii_lowercase().ends_with(".pdf"))
}

/// Records the explicit `Documented:called:` rendering override for a `Topic:`
/// item, keyed by its `#some.name` heading. Topics without a `called:` are
/// title-cased at render time, so only overrides are stored here.
fn collect_topic_title(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Topic(group) = item else {
        return;
    };
    if let Some(called) = topic_explicit_called_text(group) {
        registry
            .topic_titles
            .insert(topic_heading_key(&group.heading.parts), called);
    }
}

/// Extracts the raw `called:` text from a topic's `Documented:` section, if any.
fn topic_explicit_called_text(group: &TopicGroup) -> Option<String> {
    group
        .documented
        .as_ref()?
        .arguments
        .iter()
        .find_map(|item| match item {
            DocumentedItem::Called(called) => Some(primary_called_text(&called.called)),
            _ => None,
        })
}

/// The registry key for a topic heading: the sigil plus the dotted path, matching
/// the raw bracket-inner string the view builder sees (for example `#real.analysis`).
fn topic_heading_key(parts: &[String]) -> String {
    format!("#{}", parts.join("."))
}

fn collect_writing_aliases(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Writing(group) = item else {
        return;
    };

    for alias in &group.writing.arguments {
        if let FormOrDeclarationKind::Name(name) = &alias.form.kind {
            registry.writing.insert(name.clone(), alias.body.clone());
        }
    }
}

fn collect_mapping_writing(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Declares(group) = item else {
        return;
    };
    let Some((function_name, parameters, magnetic)) =
        declares_mapping_render_parts(&group.declares.argument)
    else {
        return;
    };
    let Some(documented) = &group.documented else {
        return;
    };

    let mut render = MappingWritingRender {
        function_name: function_name.clone(),
        parameters: parameters.clone(),
        magnetic,
        invocation_written: None,
        mapping_written: None,
    };
    for item in &documented.arguments {
        let DocumentedItem::Writing(group) = item else {
            continue;
        };
        let Some(written) = group.as_.arguments.first().map(|text| text.0.clone()) else {
            continue;
        };
        match &group.writing.argument {
            MappingWritingTarget::Mapping(form)
                if mapping_render_form_parts(form).is_some_and(|parts| {
                    parts == (function_name.clone(), parameters.clone(), magnetic)
                }) =>
            {
                render.mapping_written.get_or_insert(written);
            }
            MappingWritingTarget::Invocation(expression)
                if mapping_invocation_matches(expression, &function_name, &parameters) =>
            {
                render.invocation_written.get_or_insert(written);
            }
            _ => {}
        }
    }

    if render.invocation_written.is_some() || render.mapping_written.is_some() {
        registry.mapping_writing.push(render);
    }
}

fn declares_mapping_render_parts(target: &DeclaresTarget) -> Option<(String, Vec<String>, bool)> {
    match target {
        DeclaresTarget::Form(form) => mapping_render_form_parts(form),
        // A target that names the type it extends splits `X ::= x(i_)` into the
        // subject `X` and the expansion `x(i_)`, so the mapping may live on
        // either side.
        DeclaresTarget::Declaration(statement) => single_subject_form(&statement.subject)
            .and_then(mapping_render_form_parts)
            .or_else(|| {
                statement
                    .expansion
                    .as_ref()
                    .and_then(single_subject_form)
                    .and_then(mapping_render_form_parts)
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

fn mapping_render_form_parts(form: &FormOrDeclaration) -> Option<(String, Vec<String>, bool)> {
    let FormOrDeclarationKind::FunctionDeclaration { form, .. } = &form.kind else {
        return None;
    };
    Some((
        form.name.clone(),
        function_form_render_parameters(form),
        form.magnetic_placeholder.is_some(),
    ))
}

fn mapping_invocation_matches(
    expression: &Expression,
    function_name: &str,
    parameters: &[String],
) -> bool {
    let ExpressionKind::FunctionCall { name, arguments } = &expression.kind else {
        return false;
    };
    name == function_name
        && arguments.len() == parameters.len()
        && arguments
            .iter()
            .zip(parameters)
            .all(|(argument, parameter)| {
                matches!(
                    &argument.kind,
                    ExpressionKind::Name(name)
                        if name == parameter
                            && argument.span.end.saturating_sub(argument.span.start) == name.len()
                )
            })
}

fn reference_key(signature: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut key = String::with_capacity(signature.len() * 2);

    for byte in signature.bytes() {
        key.push(HEX[(byte >> 4) as usize] as char);
        key.push(HEX[(byte & 0x0f) as usize] as char);
    }

    key
}

fn supports_resolved_group_heading(kind: &str) -> bool {
    matches!(
        kind,
        "Defines"
            | "Realizes"
            | "Declares"
            | "Refines"
            | "States"
            | "Axiom"
            | "Theorem"
            | "Conjecture"
            | "Equivalent"
            | "Views"
    )
}

fn collect_view_render(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let TopLevelItem::Views(group) = item else {
        return;
    };
    let signature = command_header_signature(&group.heading);
    let header_parameters = command_header_signatures(&group.heading)
        .into_iter()
        .next()
        .map(|sig| sig.parameters)
        .unwrap_or_default();
    let (bidirectional, left_decl, right_decl) = match &group.endpoints {
        ViewsEndpoints::Directed { from, to, .. } => (false, &from.argument, &to.argument),
        ViewsEndpoints::Bidirectional { between, and_, .. } => {
            (true, &between.argument, &and_.argument)
        }
    };
    let left_subject = primary_declaration_statement_name(left_decl).unwrap_or_default();
    let right_subject = primary_declaration_statement_name(right_decl).unwrap_or_default();
    let left_target_sig = view_endpoint_type_signature(left_decl);
    let right_target_sig = view_endpoint_type_signature(right_decl);

    let mut called_template = None;
    let mut explicit_written = None;
    let mut explicit_forward = None;
    let mut explicit_reverse = None;

    if let Some(documented) = &group.documented {
        for doc_item in &documented.arguments {
            match doc_item {
                DocumentedItem::Called(called_group) => {
                    if called_template.is_none() {
                        called_template = Some(primary_called_text(&called_group.called));
                    }
                    if explicit_written.is_none()
                        && let Some(w) = &called_group.written
                    {
                        explicit_written = Some(primary_written_text(w));
                    }
                }
                DocumentedItem::Written(written_group) => {
                    if explicit_written.is_none() {
                        explicit_written = Some(primary_written_text(&written_group.written));
                    }
                }
                DocumentedItem::ForwardWritten(fw) => {
                    if explicit_forward.is_none() {
                        explicit_forward = fw
                            .forward_written
                            .arguments
                            .first()
                            .map(|t| t.0.clone());
                    }
                }
                DocumentedItem::ReverseWritten(rw) => {
                    if explicit_reverse.is_none() {
                        explicit_reverse = rw
                            .reverse_written
                            .arguments
                            .first()
                            .map(|t| t.0.clone());
                    }
                }
                _ => {}
            }
        }
    }

    let (forward_written, reverse_written, has_explicit_forward_written, has_explicit_reverse_written) =
        if bidirectional {
            let has_fwd = explicit_forward.is_some();
            let has_rev = explicit_reverse.is_some();
            (
                explicit_forward.unwrap_or_else(|| format!("{left_subject}?")),
                Some(explicit_reverse.unwrap_or_else(|| format!("{right_subject}?"))),
                has_fwd,
                has_rev,
            )
        } else {
            let has_w = explicit_written.is_some();
            (
                explicit_written.unwrap_or_else(|| format!("{left_subject}?")),
                None,
                has_w,
                false,
            )
        };

    registry.views.insert(
        signature.clone(),
        ViewRender {
            signature,
            header_parameters,
            canonical: group.canonically,
            bidirectional,
            left_subject,
            right_subject,
            left_target_sig,
            right_target_sig,
            called_template,
            forward_written,
            reverse_written,
            has_explicit_forward_written,
            has_explicit_reverse_written,
        },
    );
}

fn view_endpoint_type_signature(statement: &DeclarationStatement) -> Option<String> {
    if let Some(relation) = &statement.relation {
        match relation {
            DeclarationRelation::Is(TypeExpression::Command(cmd)) => {
                Some(command_expression_signature(cmd))
            }
            DeclarationRelation::Is(TypeExpression::RefinedCommand(cmd)) => {
                Some(refined_command_base_signature(cmd))
            }
            DeclarationRelation::InfixSpec { spec, .. } => Some(infix_spec_signature(spec)),
            _ => None,
        }
    } else {
        None
    }
}

fn collect_provided_call_render_rules(item: &TopLevelItem, registry: &mut RenderRegistry) {
    let Some(owner_subject) = top_level_item_subject(item) else {
        return;
    };

    match item {
        TopLevelItem::Declares(group) => {
            if let Some(requires) = &group.requires {
                collect_requires_provided_call_render_rules(requires, &owner_subject, registry);
            }
            if let Some(enables) = &group.enables {
                collect_enables_provided_call_render_rules(enables, &owner_subject, registry);
            }
        }
        TopLevelItem::Defines(group) => {
            if let Some(requires) = &group.requires {
                collect_requires_provided_call_render_rules(requires, &owner_subject, registry);
            }
            if let Some(enables) = &group.enables {
                collect_enables_provided_call_render_rules(enables, &owner_subject, registry);
            }
        }
        TopLevelItem::Realizes(group) => {
            if let Some(requires) = &group.requires {
                collect_requires_provided_call_render_rules(requires, &owner_subject, registry);
            }
            if let Some(enables) = &group.enables {
                collect_enables_provided_call_render_rules(enables, &owner_subject, registry);
            }
        }
        TopLevelItem::Refines(group) => {
            if let Some(requires) = &group.requires {
                collect_requires_provided_call_render_rules(requires, &owner_subject, registry);
            }
            if let Some(enables) = &group.enables {
                collect_enables_provided_call_render_rules(enables, &owner_subject, registry);
            }
        }
        TopLevelItem::States(group) => {
            if let Some(requires) = &group.requires {
                collect_requires_provided_call_render_rules(requires, &owner_subject, registry);
            }
            if let Some(enables) = &group.enables {
                collect_enables_provided_call_render_rules(enables, &owner_subject, registry);
            }
        }
        _ => {}
    }
}

fn top_level_item_subject(item: &TopLevelItem) -> Option<String> {
    match item {
        TopLevelItem::Declares(group) => primary_declares_target_name(&group.declares.argument),
        TopLevelItem::Defines(group) => primary_declaration_statement_name(&group.defines.argument),
        TopLevelItem::Realizes(group) => {
            primary_declaration_statement_name(&group.realizes.argument)
        }
        TopLevelItem::Refines(group) => primary_declaration_statement_name(&group.refines.argument),
        _ => None,
    }
}

fn collect_requires_provided_call_render_rules(
    requires: &RequiresSection,
    owner_subject: &str,
    registry: &mut RenderRegistry,
) {
    for item in &requires.arguments {
        let RequiresItem::Capability(group) = item else {
            continue;
        };
        collect_capability_render_rule(
            &group.capability.argument,
            group.written.as_ref(),
            owner_subject,
            registry,
        );
    }
}

fn collect_enables_provided_call_render_rules(
    enables: &EnablesSection,
    owner_subject: &str,
    registry: &mut RenderRegistry,
) {
    for item in &enables.arguments {
        match item {
            EnablesItem::Capability(group) => collect_capability_render_rule(
                &group.capability.argument,
                group.written.as_ref(),
                owner_subject,
                registry,
            ),
            EnablesItem::FromCapability(group) => collect_capability_render_rule(
                &group.capability.argument,
                group.written.as_ref(),
                owner_subject,
                registry,
            ),
            EnablesItem::FromAs(_) => {}
        }
    }
}

fn collect_capability_render_rule(
    alias: &AliasKind,
    written: Option<&WrittenSection>,
    owner_subject: &str,
    registry: &mut RenderRegistry,
) {
    let Some(written) = written else {
        return;
    };
    let AliasKind::Expression(alias) = alias else {
        return;
    };
    match &alias.lhs {
        ExpressionAliasLhs::Form(FormOrDeclaration {
            kind: FormOrDeclarationKind::FunctionDeclaration { name, form },
            ..
        }) => {
            let function_name = name.as_ref().unwrap_or(&form.name);
            if function_name != owner_subject {
                return;
            }

            registry.provided_calls.push(ProvidedCallRender {
                owner_subject: owner_subject.to_owned(),
                function_name: function_name.clone(),
                parameters: function_form_render_parameters(form),
                written: primary_written_text(written),
            });
        }
        ExpressionAliasLhs::Member(member) => {
            if member.owner != owner_subject {
                return;
            }

            registry.provided_members.push(ProvidedMemberRender {
                owner_subject: owner_subject.to_owned(),
                member_name: member.member.clone(),
                parameters: member
                    .arguments
                    .iter()
                    .map(|placeholder| placeholder.name.clone())
                    .collect(),
                written: primary_written_text(written),
            });
        }
        _ => {}
    }
}

fn function_form_render_parameters(form: &FunctionForm) -> Vec<String> {
    form.magnetic_placeholder
        .iter()
        .map(|placeholder| placeholder.name.clone())
        .chain(
            form.placeholders
                .iter()
                .map(|placeholder| placeholder.name.clone()),
        )
        .chain(
            form.variadic_parameter
                .iter()
                .map(|parameter| parameter.name.clone()),
        )
        .collect()
}

fn primary_declares_target_name(target: &DeclaresTarget) -> Option<String> {
    match target {
        DeclaresTarget::Form(form) => primary_form_name(form),
        DeclaresTarget::Declaration(statement) => primary_declaration_statement_name(statement),
    }
}

fn render_theorem_like_entries(
    heading: Option<&CommandHeader>,
    documented: Option<&DocumentedSection>,
) -> Vec<RenderEntry> {
    let Some(heading) = heading else {
        return Vec::new();
    };

    render_entries_from_parts_with_fallback(
        command_header_signatures(heading),
        None,
        documented,
        Some(fallback_theorem_like_called_text(heading)),
    )
}

fn render_entries_from_parts_with_fallback(
    signatures: Vec<CommandHeaderSignature>,
    subject_variable: Option<String>,
    documented: Option<&DocumentedSection>,
    fallback_called: Option<String>,
) -> Vec<RenderEntry> {
    let Some(documented) = documented else {
        return fallback_called
            .map(|called| {
                render_entries_from_signatures(
                    signatures,
                    subject_variable,
                    Some((called, CalledRenderSource::Called)),
                    None,
                    None,
                )
            })
            .unwrap_or_default();
    };
    let called_index = documented
        .arguments
        .iter()
        .position(|item| matches!(item, DocumentedItem::Called(_)));
    let written_index = documented
        .arguments
        .iter()
        .position(|item| matches!(item, DocumentedItem::Written(_)));

    let called = documented.arguments.iter().find_map(|item| match item {
        DocumentedItem::Called(group) => Some(group),
        _ => None,
    });
    let documented_written = documented.arguments.iter().find_map(|item| match item {
        DocumentedItem::Written(group) => Some(&group.written),
        _ => None,
    });
    let written = documented.arguments.iter().find_map(|item| match item {
        DocumentedItem::Written(group) => Some(&group.written),
        DocumentedItem::Called(group) => group.written.as_ref(),
        _ => None,
    });

    if called.is_none() && written.is_none() && fallback_called.is_none() {
        return Vec::new();
    }

    // When a `Documented:` section supplies both a top-level `called:` and a
    // top-level `written:`, whichever the author listed first names the card.
    // A `written:` nested inside `called:` never competes for the title.
    let written_names_card = match (called_index, written_index) {
        (Some(called_index), Some(written_index)) => written_index < called_index,
        (None, Some(_)) => true,
        _ => false,
    };

    let written_text = written.map(primary_written_text);
    let title_from_written = written_names_card
        .then_some(documented_written)
        .flatten()
        .map(|written| (primary_written_text(written), CalledRenderSource::Written));

    let called_template = called.map(|called| primary_called_text(&called.called));
    let called_text = title_from_written
        .or_else(|| {
            called_template
                .clone()
                .map(|called| (called, CalledRenderSource::Called))
        })
        .or_else(|| {
            written_text
                .clone()
                .map(|written| (written, CalledRenderSource::Written))
        })
        .or_else(|| fallback_called.map(|called| (called, CalledRenderSource::Called)));
    render_entries_from_signatures(
        signatures,
        subject_variable,
        called_text,
        written_text,
        called_template,
    )
}

fn render_entries_from_signatures(
    signatures: Vec<CommandHeaderSignature>,
    subject_variable: Option<String>,
    called: Option<(String, CalledRenderSource)>,
    written: Option<String>,
    called_template: Option<String>,
) -> Vec<RenderEntry> {
    signatures
        .into_iter()
        .map(|signature| {
            let signature_text = signature.signature;
            let (called_text, called_source) = called
                .clone()
                .unwrap_or_else(|| (signature_text.clone(), CalledRenderSource::Called));

            RenderEntry {
                signature: signature_text,
                render: CommandRender {
                    subject_variable: subject_variable.clone(),
                    parameters: signature.parameters,
                    variadic_parameters: signature.variadic_parameters,
                    mapping_parameter: signature.mapping_parameter,
                    called: called_text,
                    called_source,
                    written: written.clone(),
                    called_template: called_template.clone(),
                },
            }
        })
        .collect()
}

fn fallback_theorem_like_called_text(heading: &CommandHeader) -> String {
    match heading {
        CommandHeader::Command(header) => title_case_label(&format_chain(&header.chain)),
        CommandHeader::Infix(header) => title_case_label(&format_chain(&header.chain)),
        CommandHeader::InfixSpec(header) => title_case_label(&format_chain(&header.chain)),
        CommandHeader::Refined(header) => title_case_label(&command_header_signature(
            &CommandHeader::Refined(header.clone()),
        )),
    }
}

fn title_case_label(label: &str) -> String {
    label
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .enumerate()
        .map(|(index, word)| title_case_word(word, index == 0))
        .collect::<Vec<_>>()
        .join(" ")
}

fn title_case_word(word: &str, is_first: bool) -> String {
    let lower = word.to_ascii_lowercase();
    if !is_first && is_title_case_stop_word(&lower) {
        return lower;
    }

    let mut chars = lower.chars();
    let Some(first) = chars.next() else {
        return lower;
    };
    format!(
        "{}{}",
        first.to_ascii_uppercase(),
        chars.collect::<String>()
    )
}

fn is_title_case_stop_word(word: &str) -> bool {
    matches!(
        word,
        "a" | "an"
            | "and"
            | "as"
            | "at"
            | "but"
            | "by"
            | "for"
            | "from"
            | "in"
            | "into"
            | "nor"
            | "of"
            | "on"
            | "or"
            | "over"
            | "the"
            | "to"
            | "via"
            | "with"
    )
}
